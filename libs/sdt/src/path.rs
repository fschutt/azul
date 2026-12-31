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

/// What the name of a file or of one of its folders says it holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecretName {
    /// `.env`: the settings of a program with its passwords.
    Env,
    /// `.env.production` and all others of the family but the examples.
    EnvOf,
    /// The folder of a version control: every version of the source.
    Git,
    Svn,
    Hg,
    /// `*.pem`: a key, or certificates that everybody may read.
    Pem,
    /// `id_ed25519` and its like.
    SshKey,
    /// `*.key`: a key, or something else with that name (a talk of Keynote).
    KeyFile,
    /// `*.p12`, `*.jks` and their like: a box of keys.
    KeyBox,
    /// `config.php.bak`, `settings.yml~`, `.index.php.swp`: the source of a program under a name that no server runs.
    SourceCopy,
}

impl SecretName {
    /// The rule, as a person reads it.
    #[must_use]
    pub fn pattern(self) -> &'static str {
        match self {
            SecretName::Env => ".env",
            SecretName::EnvOf => ".env.*",
            SecretName::Git => ".git/",
            SecretName::Svn => ".svn/",
            SecretName::Hg => ".hg/",
            SecretName::Pem => "*.pem",
            SecretName::SshKey => "id_*",
            SecretName::KeyFile => "*.key",
            SecretName::KeyBox => "*.p12, *.pfx, *.jks, *.keystore, *.ppk, *.kdbx",
            SecretName::SourceCopy => "a copy of a source file: *.php.bak, *.php~, .*.php.swp",
        }
    }

    /// Whether what the file holds can show that it is no secret.
    #[must_use]
    pub fn is_judged_by_content(self) -> bool {
        match self {
            SecretName::Pem | SecretName::SshKey | SecretName::KeyFile => true,
            SecretName::Env | SecretName::EnvOf | SecretName::Git | SecretName::Svn | SecretName::Hg | SecretName::KeyBox | SecretName::SourceCopy => false,
        }
    }

    /// Whether a library may bring such a file, for its tests or by an oversight of its makers.
    #[must_use]
    pub fn comes_with_libraries(self) -> bool {
        match self {
            SecretName::Pem | SecretName::KeyFile | SecretName::KeyBox | SecretName::SourceCopy => true,
            SecretName::Env | SecretName::EnvOf | SecretName::Git | SecretName::Svn | SecretName::Hg | SecretName::SshKey => false,
        }
    }
}

/// The names that PHP runs: a file with one of these extensions is never sent as bytes by us.
#[must_use]
pub fn runs_as_code(name: &str) -> bool {
    matches!(extension(name).as_str(), "php" | "php3" | "php4" | "php5" | "php7" | "php8" | "phtml" | "pht" | "phps" | "phar" | "inc")
}

/// What stands after the last dot, in small letters.
fn extension(name: &str) -> String {
    name.rsplit_once('.').map_or("", |(_, extension)| extension).to_ascii_lowercase()
}

/// Whether a file of this name is the source or the settings of a program that runs on a server. A script or a style of a page is none: every
/// visitor reads it anyway.
fn is_source(name: &str) -> bool {
    runs_as_code(name)
        || matches!(
            extension(name).as_str(),
            "asp" | "aspx" | "ashx" | "cfg" | "cgi" | "cnf" | "conf" | "config" | "cs" | "env" | "go" | "ini" | "java" | "jsp" | "lua" | "pl" | "properties" | "py" | "rb" | "rs" | "sh" | "sql" | "toml" | "vb" | "yaml" | "yml"
        )
}

/// Whether a file is a copy of a source file that an editor or a person made: `config.php.bak`, `db.php~`, `.index.php.swp`, `a.php.old2`, `a.php_old`.
fn is_source_copy(name: &str) -> bool {
    static ENDINGS: [&str; 9] = ["bak", "backup", "old", "orig", "save", "sav", "copy", "swp", "swo"];
    let copy = |word: &str| ENDINGS.contains(&word.trim_end_matches(|sign: char| sign.is_ascii_digit()));
    if let Some(source) = name.strip_suffix('~') {
        return is_source(source);
    }
    let Some((stem, last)) = name.rsplit_once('.') else { return false };
    let last = last.to_ascii_lowercase();
    if copy(&last) {
        return is_source(stem);
    }
    // `config.php_old`, `config.php-bak`.
    last.split_once(['_', '-']).is_some_and(|(source, rest)| copy(rest) && is_source(&format!("{stem}.{source}")))
}

/// Whether a file is one of the family of `.env`. `None`: it is not. The examples hold the names of the settings and no values.
fn env_file(name: &str) -> Option<EnvFile> {
    let rest = name.get(..4).filter(|start| start.eq_ignore_ascii_case(".env")).and_then(|_| name.get(4..))?;
    match rest.chars().next() {
        None => Some(EnvFile::Own),
        Some('.' | '-' | '_' | '~') => Some(if matches!(extension(name).as_str(), "example" | "sample" | "template" | "dist") { EnvFile::Example } else { EnvFile::Other }),
        Some(_) => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EnvFile {
    Own,
    Other,
    Example,
}

fn is_key_box(name: &str) -> bool {
    matches!(extension(name).as_str(), "p12" | "pfx" | "jks" | "keystore" | "ppk" | "kdbx")
}

/// Why the builder refuses this path unless the owner names it (section 2.6, rule 3): a folder or a
/// file whose name says it holds a secret. `None` for every other path.
#[must_use]
pub fn secret_name(path: &str) -> Option<SecretName> {
    // Some names are judged by what the file holds, so one of them on the way hides none that is refused by its name alone.
    let (mut sure, mut pem, mut key, mut file) = (None, None, None, None);
    for segment in path.split('/') {
        match env_file(segment) {
            Some(EnvFile::Own) => return Some(SecretName::Env),
            Some(EnvFile::Other) => return Some(SecretName::EnvOf),
            Some(EnvFile::Example) | None => {}
        }
        match segment {
            ".git" => return Some(SecretName::Git),
            ".svn" => return Some(SecretName::Svn),
            ".hg" => return Some(SecretName::Hg),
            _ => {}
        }
        if segment.ends_with(".pem") {
            pem = Some(SecretName::Pem);
        }
        if is_ssh_key(segment) {
            key = Some(SecretName::SshKey);
        } else if is_key_box(segment) {
            sure = Some(SecretName::KeyBox);
        } else if is_source_copy(segment) {
            sure = Some(SecretName::SourceCopy);
        } else if extension(segment) == "key" {
            file = Some(SecretName::KeyFile);
        }
    }
    sure.or(pem).or(key).or(file)
}

/// Whether a file of this name holds the sign-ins or the rules of Apache under another name than the one that Apache keeps back: `htpasswd`, `htpasswd.txt`,
/// `admin.htpasswd`, `_htaccess`. A page about them (`/htpasswd-generator`, `/tools/htpasswd.php`) and a plain `htaccess.txt` to take home are none.
fn is_of_apache(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    if matches!(extension(&name).as_str(), "htpasswd" | "htdigest" | "htaccess") {
        return true;
    }
    let bare = name.trim_start_matches(['_', '-']);
    let is_put_aside = bare.len() < name.len();
    let Some(rest) = ["htpasswd", "htdigest"].iter().find_map(|start| bare.strip_prefix(start)).or_else(|| bare.strip_prefix("htaccess").filter(|_| is_put_aside)) else { return false };
    match rest.chars().next() {
        None | Some('~') => true,
        // As text, or in a way that a browser saves. A script answers for itself.
        Some('.' | '_') => !runs_as_code(&name) && matches!(content_type(&name), "application/octet-stream" | "text/plain; charset=utf-8"),
        Some(_) => false,
    }
}

/// Whether no visitor ever gets what lies at this address (decoded, starting with `/`), whatever a package holds there and whoever would send it: the
/// settings of a program, the folder of a version control, a box of keys, the files with which Apache is set up, and the source of a program under a
/// name that no server runs (`config.inc`, `index.php.bak`). The app of the site still reads such a file from its folder.
#[must_use]
pub fn never_sent(address: &str) -> bool {
    // The last part alone: an app may have a page `/htpasswd/`.
    address.rsplit('/').next().is_some_and(is_of_apache) || address.split('/').any(|segment| {
        env_file(segment).is_some()
            || [".git", ".svn", ".hg"].iter().any(|folder| segment.eq_ignore_ascii_case(folder))
            || segment.get(..3).is_some_and(|start| start.eq_ignore_ascii_case(".ht"))
            || is_key_box(segment)
            || is_source_copy(segment)
            || matches!(extension(segment).as_str(), "inc" | "phps")
    })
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
        "txt" | "text" | "sh" => "text/plain; charset=utf-8",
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
