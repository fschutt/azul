//! The feature blocks of the Storage Server page.
//!
//! The words and the pictures of every block are in `doc/storage_pages/storage_server.toml`. This
//! module reads the file, checks it and prints the blocks.

use super::sdk::{esc_html, STATUS_PLANNED};
use serde_derive::Deserialize;
use std::collections::BTreeSet;

/// The content file, compiled into the binary.
pub static CONTENT: &str = include_str!("../../../storage_pages/storage_server.toml");

/// One picture of AzCtl.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Image {
    pub id: String,
    /// The file name under `doc/storage_pages/img/`.
    pub file: String,
    pub alt: String,
    pub width: u32,
    pub height: u32,
}

/// One feature block.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Feature {
    pub id: String,
    pub name: String,
    /// One or two sentences.
    pub text: Vec<String>,
    /// Absent for a feature AzCtl shows today, `planned` for one that is not built.
    #[serde(default)]
    pub status: Option<String>,
    /// The id of an [`Image`].
    #[serde(default)]
    pub image: Option<String>,
}

/// The whole content file.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Content {
    #[serde(default, rename = "image")]
    pub images: Vec<Image>,
    #[serde(default, rename = "feature")]
    pub features: Vec<Feature>,
}

/// The folder of the pictures on the site, below the root.
pub const IMAGE_DIR: &str = "storage-pages/img";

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
        let mut out = Vec::new();
        let mut ids = BTreeSet::new();
        let mut used = BTreeSet::new();
        if self.features.is_empty() {
            out.push("there is no feature".to_string());
        }
        for f in &self.features {
            if !ids.insert(f.id.as_str()) {
                out.push(format!("the feature `{}` is listed twice", f.id));
            }
            if f.id.is_empty()
                || !f
                    .id
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
            {
                out.push(format!("`{}` is not an id of lowercase letters and hyphens", f.id));
            }
            if f.name.trim().is_empty() {
                out.push(format!("the feature `{}` has no name", f.id));
            }
            if f.text.is_empty() || f.text.len() > 2 {
                out.push(format!("the feature `{}` needs one or two sentences", f.id));
            }
            match f.status.as_deref() {
                None | Some("planned") => {}
                Some(other) => out.push(format!(
                    "the feature `{}` has the status `{other}`; use `planned` or nothing",
                    f.id
                )),
            }
            if let Some(img) = &f.image {
                if !self.images.iter().any(|i| &i.id == img) {
                    out.push(format!("the feature `{}` names the unknown image `{img}`", f.id));
                } else if !used.insert(img.as_str()) {
                    out.push(format!("the image `{img}` is used by two features"));
                }
            }
        }
        let mut image_ids = BTreeSet::new();
        for i in &self.images {
            if !image_ids.insert(i.id.as_str()) {
                out.push(format!("the image `{}` is listed twice", i.id));
            }
            if i.alt.trim().is_empty() {
                out.push(format!("the image `{}` has no alt text", i.id));
            }
            if i.width == 0 || i.height == 0 {
                out.push(format!("the image `{}` has no size", i.id));
            }
        }
        out
    }
}

/// The sections of the page.
pub fn sections(content: &Content) -> String {
    let mut out = String::new();
    out.push_str("<link rel=\"stylesheet\" href=\"/storage-pages.css\">\n");
    out.push_str(
        "<section class=\"sp-section\" id=\"features\" aria-labelledby=\"sp-features-heading\">\n\
         <div class=\"container\">\n\
         <h2 id=\"sp-features-heading\">Features</h2>\n\
         <div class=\"sp-features\">\n",
    );
    for f in &content.features {
        let image = f
            .image
            .as_ref()
            .and_then(|id| content.images.iter().find(|i| &i.id == id));
        let id = esc_html(&f.id);
        out.push_str(&format!(
            "<article class=\"sp-feature{}\" id=\"{id}\" aria-labelledby=\"sp-name-{id}\">\n",
            if image.is_some() { " has-image" } else { "" }
        ));
        out.push_str("<div class=\"sp-feature-text\">\n");
        out.push_str(&format!(
            "<div class=\"sp-feature-head\"><h3 id=\"sp-name-{id}\">{}</h3>",
            esc_html(&f.name)
        ));
        if f.status.as_deref() == Some("planned") {
            out.push_str(&format!("<span class=\"sp-status\">{STATUS_PLANNED}</span>"));
        }
        out.push_str("</div>\n");
        for sentence in &f.text {
            out.push_str(&format!("<p>{}</p>\n", esc_html(sentence)));
        }
        out.push_str("</div>\n");
        if let Some(img) = image {
            out.push_str(&format!(
                "<figure class=\"sp-figure\"><img src=\"/{IMAGE_DIR}/{}\" width=\"{}\" height=\"{}\" \
                 alt=\"{}\" loading=\"lazy\" decoding=\"async\"></figure>\n",
                esc_html(&img.file),
                img.width,
                img.height,
                esc_html(&img.alt)
            ));
        }
        out.push_str("</article>\n");
    }
    out.push_str("</div>\n</div>\n</section>\n");
    out
}
