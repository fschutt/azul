//! Paths of a container (section 2.8 "A file row", rule 9 of section 2.14), the names the builder
//! refuses unless the owner names them (section 2.6, rule 3), and the content type of an extension.

use unicode_normalization::is_nfc;

use crate::error::{Result, SdtError};

/// Checks a path as the reader and the builder both hold it: percent-decoded, NFC, UTF-8, starting with
/// `/`, at most `max_bytes` long, with no `.` or `..` segment, no empty segment, no backslash, no NUL
/// and no control character.
///
/// # Errors
///
/// Rule 9 of section 2.14: `sdt-reject-path-length`, `-form`, `-char`, `-nfc` or `-segment`.
pub fn check_path(path: &str, max_bytes: usize) -> Result<()> {
    if path.len() > max_bytes {
        return Err(SdtError::reject(9, "sdt-reject-path-length", format!("a path is {} bytes, the limit is {max_bytes} (the setting path-bytes)", path.len())));
    }
    if !path.starts_with('/') {
        return Err(SdtError::reject(9, "sdt-reject-path-form", format!("the path {path:?} does not start with /")));
    }
    if path.chars().any(|c| c == '\\' || c == '\0' || c.is_control()) {
        return Err(SdtError::reject(9, "sdt-reject-path-char", format!("the path {path:?} holds a backslash, a NUL or a control character")));
    }
    if !is_nfc(path) {
        return Err(SdtError::reject(9, "sdt-reject-path-nfc", format!("the path {path:?} is not in Unicode normal form C")));
    }
    for segment in path[1..].split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(SdtError::reject(9, "sdt-reject-path-segment", format!("the path {path:?} has an empty segment, a . or a ..")));
        }
    }
    Ok(())
}

/// The path with its case folded, for the check that two paths do not collide on a disk that folds case.
#[must_use]
pub fn fold(path: &str) -> String {
    path.chars().flat_map(char::to_lowercase).collect()
}

/// The folder of a path: `/a/b/c.html` is `/a/b`, `/c.html` is the empty text.
#[must_use]
pub fn folder(path: &str) -> &str {
    path.rfind('/').map_or("", |at| &path[..at])
}

/// A scope as the reader holds it: `./x/` is `/x/`.
#[must_use]
pub fn scope_of(text: &str) -> Option<String> {
    if let Some(rest) = text.strip_prefix("./") {
        return Some(format!("/{rest}"));
    }
    text.starts_with('/').then(|| text.to_string())
}

/// Whether `path` lies inside `scope` (`/` holds everything; `/docs/` holds `/docs/a.html`).
#[must_use]
pub fn inside_scope(path: &str, scope: &str) -> bool {
    if scope.ends_with('/') {
        path.starts_with(scope)
    } else {
        path == scope || path.strip_prefix(scope).is_some_and(|rest| rest.starts_with('/'))
    }
}

/// Whether a file with this name is a key of SSH: `id_ed25519`, `id_rsa_old.txt`, `id_work`, `id_work.pub`. The texts of a program in Indonesian have
/// such a name too (`id_ID.php`, `id_ID/`), and so has its code (`id_map.php`). The packager looks into the file as well.
fn is_ssh_key(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("id_") else { return false };
    if ["rsa", "dsa", "ecdsa", "ed25519", "xmss"].iter().any(|kind| rest.starts_with(kind)) {
        return true;
    }
    match rest.rsplit_once('.').map(|(_, ending)| ending.to_ascii_lowercase()).as_deref() {
        // Two capitals are a country.
        None => !(rest.len() == 2 && rest.bytes().all(|byte| byte.is_ascii_uppercase())),
        Some("pub" | "key" | "old" | "bak" | "ppk") => true,
        Some(_) => false,
    }
}

/// Why the builder refuses this path unless the owner names it (section 2.6, rule 3): a folder or a
/// file whose name says it holds a secret. `None` for every other path.
#[must_use]
pub fn secret_name(path: &str) -> Option<&'static str> {
    // The packager lets a file with one of these two names in when it holds no key, so a `.env` in such a folder has to be called a `.env`.
    let (mut pem, mut key) = (None, None);
    for segment in path.split('/') {
        if segment == ".env" {
            return Some(".env");
        }
        if segment == ".git" {
            return Some(".git/");
        }
        if segment.ends_with(".pem") {
            pem = Some("*.pem");
        }
        if is_ssh_key(segment) {
            key = Some("id_*");
        }
    }
    pem.or(key)
}

/// The `Content-Type` of a file by its extension. `text/*` carries `charset=utf-8`; `.wasm` is
/// `application/wasm`.
#[must_use]
pub fn content_type(path: &str) -> &'static str {
    let name = path.rsplit('/').next().unwrap_or(path);
    let extension = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => extension.to_ascii_lowercase(),
        _ => return "application/octet-stream",
    };
    match extension.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "txt" | "text" => "text/plain; charset=utf-8",
        "md" => "text/markdown; charset=utf-8",
        "csv" => "text/csv; charset=utf-8",
        "xml" => "text/xml; charset=utf-8",
        "json" => "application/json",
        "webmanifest" => "application/manifest+json",
        "wasm" => "application/wasm",
        "pdf" => "application/pdf",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "mp3" => "audio/mpeg",
        "ogg" => "audio/ogg",
        "wav" => "audio/wav",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "zip" => "application/zip",
        _ => "application/octet-stream",
    }
}

/// The endings of files that [`content_type`] has no type for.
static MORE_FILES: [&str; 53] = [
    "map", "eot", "bmp", "tif", "tiff", "heic", "jxl", "apng", "m4a", "m4v", "m4s", "aac", "flac", "opus", "ogv", "mov", "mpd", "m3u8", "ts", "vtt",
    "srt", "cjs", "data", "bin", "dat", "yaml", "yml", "geojson", "pmtiles", "rss", "atom", "glb", "gltf", "ktx2", "hdr", "stl", "docx", "xlsx",
    "pptx", "epub", "gz", "br", "zst", "tar", "tgz", "7z", "exe", "dmg", "msi", "apk", "deb", "rpm", "iso",
];

/// Whether a file of this media type is a page.
#[must_use]
pub fn is_page(media: &str) -> bool {
    ["text/html", "application/xhtml+xml"].iter().any(|page| media.get(..page.len()).is_some_and(|start| start.eq_ignore_ascii_case(page)))
}

/// Whether the last part of an address is the name of a file that is no page (`/assets/app.js`, `/logo.png`), whether or not such a file is there.
/// `types` are the `[types]` of the site. An ending that nobody knows says nothing: `/user/jane.doe` may be a page of an app.
#[must_use]
pub fn names_file(address: &str, types: &[(String, String)]) -> bool {
    let name = address.rsplit('/').next().unwrap_or(address);
    let Some((stem, extension)) = name.rsplit_once('.') else { return false };
    if stem.is_empty() {
        return false;
    }
    let extension = extension.to_ascii_lowercase();
    if let Some((_, media)) = types.iter().find(|(known, _)| *known == extension) {
        return !is_page(media);
    }
    let media = content_type(name);
    MORE_FILES.contains(&extension.as_str()) || !(is_page(media) || media == "application/octet-stream")
}

#[cfg(test)]
#[path = "path_test.rs"]
mod tests;
