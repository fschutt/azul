//! The files of a packed app: each is named by its content, so that the same picture on two pages is one file, and a file that did not
//! change keeps its address in the next version.

use std::collections::{BTreeMap, BTreeSet};

use azlin_sdt::appdesc::{content_name, AppFile};
use azul_core::resources::{ImageRef, NamedFont, RawImage, RawImageData, RawImageFormat};
use azul_css::props::basic::font::FontRef;

use super::{
    css::{family_name, Fonts},
    page::Files,
};

/// The files of all pages.
#[derive(Default)]
pub struct Store {
    files: BTreeMap<String, AppFile>,
    /// The fonts of the app (`AppConfig::bundled_fonts`), by their name in lower case.
    bundled: BTreeMap<String, (String, Vec<u8>)>,
    /// The `@font-face` rules of the page that is being written.
    faces: BTreeSet<String>,
    /// What the app has and the pages do not.
    pub left_out: BTreeSet<&'static str>,
}

/// The pixels of a picture as a PNG holds them: colours that were multiplied by their alpha are divided by it again.
#[must_use]
pub fn straight(mut picture: RawImage) -> RawImage {
    if !picture.premultiplied_alpha || !matches!(picture.data_format, RawImageFormat::RGBA8 | RawImageFormat::BGRA8) {
        return picture;
    }
    if let RawImageData::U8(pixels) = picture.pixels {
        let mut pixels = pixels.into_library_owned_vec();
        for pixel in pixels.chunks_exact_mut(4) {
            let alpha = u32::from(pixel[3]);
            if alpha > 0 && alpha < 255 {
                for channel in &mut pixel[..3] {
                    *channel = u8::try_from((u32::from(*channel) * 255 + alpha / 2) / alpha).unwrap_or(255);
                }
            }
        }
        picture.pixels = RawImageData::U8(pixels.into());
        picture.premultiplied_alpha = false;
    }
    picture
}

/// The type of a font file by its first bytes.
fn font_kind(bytes: &[u8]) -> &'static str {
    match bytes.get(..4) {
        Some(b"OTTO") => "otf",
        Some(b"wOF2") => "woff2",
        Some(b"wOFF") => "woff",
        Some(b"ttcf") => "ttc",
        _ => "ttf",
    }
}

/// A word for the name of a file: letters, digits and `-`.
#[must_use]
pub fn slug(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars().take(64) {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out = out.trim_end_matches('-').to_string();
    if out.is_empty() {
        "file".to_string()
    } else {
        out
    }
}

impl Store {
    #[must_use]
    pub fn new(bundled: &[NamedFont]) -> Self {
        let bundled = bundled.iter().map(|font| (font.name.as_str().trim().to_lowercase(), (font.name.as_str().to_string(), font.bytes.as_ref().to_vec()))).collect();
        Self { bundled, ..Self::default() }
    }

    /// Keeps a file under a name with the hash of its content; gives its address.
    pub fn hashed(&mut self, stem: &str, ext: &str, bytes: Vec<u8>, role: &str) -> String {
        let path = content_name(stem, &bytes, ext);
        let framework = path.starts_with(azlin_sdt::appdesc::FRAMEWORK_DIR);
        self.files.entry(path.clone()).or_insert_with(|| AppFile { path: path.clone(), bytes, role: role.to_string(), hashed: true, framework });
        path
    }

    /// Keeps a file under a name of its own.
    pub fn named(&mut self, path: &str, bytes: Vec<u8>, role: &str) {
        self.files.insert(path.to_string(), AppFile { path: path.to_string(), bytes, role: role.to_string(), ..AppFile::default() });
    }

    fn face(&mut self, name: &str, bytes: Vec<u8>) {
        let kind = font_kind(&bytes);
        let address = self.hashed(&format!("/az/font/{}", slug(name)), kind, bytes, "font");
        self.faces.insert(format!("@font-face{{font-family:{};src:url(\"{address}\");font-display:swap}}\n", family_name(name)));
    }

    /// The `@font-face` rules since the last call.
    pub fn take_faces(&mut self) -> String {
        std::mem::take(&mut self.faces).into_iter().collect()
    }

    #[must_use]
    pub fn into_files(self) -> Vec<AppFile> {
        self.files.into_values().collect()
    }
}

impl Fonts for Store {
    fn embedded(&mut self, font: &FontRef) -> Option<String> {
        let parsed = azul_layout::font_ref_to_parsed_font(font);
        let Some(bytes) = parsed.original_bytes.as_ref() else {
            self.left_out("a font whose file is not at hand");
            return None;
        };
        let bytes: Vec<u8> = bytes.as_slice().to_vec();
        // Two fonts of one name are two families, so the name has a part of the content.
        let name = format!("{} {}", parsed.font_name.as_deref().unwrap_or("Font"), &azlin_sdt::appdesc::hash_token(&bytes)[..8]);
        self.face(&name, bytes);
        Some(name)
    }

    fn left_out(&mut self, what: &'static str) {
        self.left_out.insert(what);
    }

    fn named(&mut self, family: &str) {
        let key = family.trim().trim_matches(['"', '\'']).to_lowercase();
        if let Some((name, bytes)) = self.bundled.get(&key).cloned() {
            self.face(&name, bytes);
        }
    }
}

impl Files for Store {
    fn picture(&mut self, image: &ImageRef) -> Option<String> {
        let raw = straight(image.get_rawimage()?);
        let bytes = azul_layout::image::encode::encode_png(&raw).into_result().ok()?.into_library_owned_vec();
        Some(self.hashed("/az/img/p", "png", bytes, "image"))
    }
}
