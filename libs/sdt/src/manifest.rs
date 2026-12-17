//! The manifest of a container (section 2.8): one JSON object in the style of a Web App Manifest, with
//! everything that is ours in the object `sdt`.
//!
//! This cut writes and reads: the identity of the site and of the build, `scope` and `start_url`, the
//! front page (`entry`), the 404 page (`not_found`), the directory index names, the epoch of the file
//! key, the counts, `files` with rows of kind `file`, and the three members of an application (`app`,
//! `runtimes`, `requires`; see [`crate::app`]). Everything else the specification names is
//! refused with `sdt-not-in-cut` (routes, urls, serviceworker, headers,
//! redirects, negotiate, paged `files`, the kinds alias, redirect and gone, a status other than 200, a
//! body other than `identity`, a `trailing_slash` other than `keep`), and a critical name this build does not implement is refused by
//! rule 20. A member that is neither is ignored, as the specification says.

use std::collections::{HashMap, HashSet};

use crate::{
    app::{self, Declared},
    error::{Result, SdtError},
    json::{Json, MAX_INT},
    limits::{bytes_text, raise_text, Limits},
    path::{check_path, fold, inside_scope, scope_of},
    text::{base64url, hex, unhex},
};

/// The format number of the manifest.
pub const FORMAT: u64 = 1;
/// The members of `sdt` that, named in `crit`, this build implements.
pub static UNDERSTOOD: [&str; 8] = ["files", "entry", "not_found", "trailing_slash", "index", "app", "runtimes", "requires"];
/// Members of `sdt` that the specification has and this cut refuses.
static REFUSED: [&str; 7] = ["routes", "urls", "serviceworker", "headers", "redirects", "negotiate", "pages"];
/// The most index names and the most bodies of an entry.
const MAX_INDEX_NAMES: usize = 8;
const MAX_BODIES: usize = 8;

/// The encoding of a body (section 2.6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Enc {
    Identity,
    Gzip,
    Br,
}

impl Enc {
    /// The word in the manifest.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Enc::Identity => "identity",
            Enc::Gzip => "gzip",
            Enc::Br => "br",
        }
    }
}

/// One body of an entry: where its bytes are and what they hash to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Body {
    pub enc: Enc,
    pub block: u64,
    pub offset: u64,
    pub length: u64,
    /// The SHA-256 of the stored body.
    pub sha256: [u8; 32],
}

/// One servable path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileRow {
    pub path: String,
    pub content_type: String,
    pub bodies: Vec<Body>,
    /// The first 16 bytes of the identity body's SHA-256, base64url.
    pub etag: String,
    pub hot: bool,
    pub immutable: bool,
}

impl FileRow {
    /// The etag of an identity body with this hash.
    #[must_use]
    pub fn etag_of(identity_sha256: &[u8; 32]) -> String {
        base64url(&identity_sha256[..16])
    }

    /// The identity body, which every row has.
    #[must_use]
    pub fn identity(&self) -> Option<&Body> {
        self.bodies.iter().find(|body| body.enc == Enc::Identity)
    }
}

/// What the manifest says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub name: String,
    pub lang: Option<String>,
    pub start_url: String,
    pub scope: String,
    pub site_id: [u8; 16],
    pub container_id: [u8; 16],
    pub version: u64,
    pub built_at: u64,
    pub generator: String,
    pub base: String,
    pub entry: Option<String>,
    pub not_found: Option<String>,
    pub index: Vec<String>,
    pub block_log2: u8,
    pub block_count: u32,
    pub epoch: u32,
    pub icons: Vec<String>,
    /// `sdt.app`, `sdt.runtimes` and `sdt.requires`: empty for a plain site.
    pub declared: Declared,
    pub files: Vec<FileRow>,
}

fn s(text: &str) -> Json {
    Json::Str(text.to_string())
}

impl Manifest {
    /// The manifest as a JSON value, members in their fixed order.
    #[must_use]
    pub fn to_json(&self) -> Json {
        let mut top = vec![("name".to_string(), s(&self.name))];
        if let Some(lang) = &self.lang {
            top.push(("lang".to_string(), s(lang)));
        }
        top.push(("start_url".to_string(), s(&self.start_url)));
        top.push(("scope".to_string(), s(&self.scope)));
        if !self.icons.is_empty() {
            let icons = self.icons.iter().map(|src| Json::Obj(vec![("src".to_string(), s(src))])).collect();
            top.push(("icons".to_string(), Json::Arr(icons)));
        }
        let mut sdt = vec![
            ("format".to_string(), Json::Int(FORMAT)),
            ("site_id".to_string(), s(&hex(&self.site_id))),
            ("container_id".to_string(), s(&hex(&self.container_id))),
            ("version".to_string(), Json::Int(self.version)),
            ("built_at".to_string(), Json::Int(self.built_at)),
            ("generator".to_string(), s(&self.generator)),
            ("base".to_string(), s(&self.base)),
        ];
        if let Some(entry) = &self.entry {
            sdt.push(("entry".to_string(), s(entry)));
        }
        if let Some(not_found) = &self.not_found {
            sdt.push(("not_found".to_string(), s(not_found)));
        }
        let critical = self.declared.critical();
        if !critical.is_empty() {
            sdt.push(("crit".to_string(), Json::Arr(critical.into_iter().map(s).collect())));
        }
        sdt.extend(self.declared.members());
        sdt.push(("trailing_slash".to_string(), s("keep")));
        sdt.push(("index".to_string(), Json::Arr(self.index.iter().map(|name| s(name)).collect())));
        sdt.push(("block_log2".to_string(), Json::Int(u64::from(self.block_log2))));
        sdt.push(("keys".to_string(), Json::Obj(vec![("epoch".to_string(), Json::Int(u64::from(self.epoch)))])));
        sdt.push((
            "counts".to_string(),
            Json::Obj(vec![("files".to_string(), Json::Int(self.files.len() as u64)), ("blocks".to_string(), Json::Int(u64::from(self.block_count)))]),
        ));
        let rows = self.files.iter().map(row_json).collect();
        sdt.push(("files".to_string(), Json::Arr(rows)));
        top.push(("sdt".to_string(), Json::Obj(sdt)));
        Json::Obj(top)
    }
}

fn row_json(row: &FileRow) -> Json {
    let mut members = vec![("path".to_string(), s(&row.path)), ("kind".to_string(), s("file")), ("type".to_string(), s(&row.content_type))];
    if row.hot {
        members.push(("hot".to_string(), Json::Bool(true)));
    }
    if row.immutable {
        members.push(("immutable".to_string(), Json::Bool(true)));
    }
    let bodies = row
        .bodies
        .iter()
        .map(|body| {
            Json::Obj(vec![
                ("enc".to_string(), s(body.enc.word())),
                ("block".to_string(), Json::Int(body.block)),
                ("offset".to_string(), Json::Int(body.offset)),
                ("length".to_string(), Json::Int(body.length)),
                ("sha256".to_string(), s(&hex(&body.sha256))),
            ])
        })
        .collect();
    members.push(("bodies".to_string(), Json::Arr(bodies)));
    members.push(("etag".to_string(), s(&row.etag)));
    Json::Obj(members)
}

/// What the prelude and the footer already say, which the manifest must agree with.
pub struct Context {
    pub site_id: [u8; 16],
    pub container_id: [u8; 16],
    pub version: u64,
    pub block_log2: u8,
    pub block_count: u32,
}

fn text<'a>(object: &'a Json, name: &str, what: &str) -> Result<&'a str> {
    object.get(name).and_then(Json::as_str).ok_or_else(|| SdtError::reject(15, "sdt-reject-member", format!("{what} has no text member {name}")))
}

fn integer(object: &Json, name: &str, what: &str) -> Result<u64> {
    object.get(name).and_then(Json::as_int).ok_or_else(|| SdtError::reject(15, "sdt-reject-member", format!("{what} has no integer member {name}")))
}

fn ids(object: &Json, name: &str, expected: &[u8; 16], rule: u8) -> Result<()> {
    let value = text(object, name, "sdt")?;
    match unhex::<16>(value) {
        Some(found) if found == *expected => Ok(()),
        _ => Err(SdtError::reject(rule, "sdt-reject-id", format!("the {name} of the manifest is not the one of the prelude"))),
    }
}

/// Reads a manifest and applies the rules of section 2.14 that are about it.
///
/// # Errors
///
/// The rules 4, 9 to 11, 13, 15 to 17 and 20 (`sdt-reject-*`), `sdt-not-in-cut` for what the cut leaves
/// out, and `sdt-too-large` for more rows than `limits.entries` and a body over `limits.entry_bytes`.
pub fn from_json(json: &Json, context: &Context, limits: &Limits) -> Result<Manifest> {
    if json.as_obj().is_none() {
        return Err(SdtError::reject(15, "sdt-reject-member", "the manifest is not an object"));
    }
    let name = text(json, "name", "the manifest")?.to_string();
    let lang = json.get("lang").and_then(Json::as_str).map(str::to_string);
    let scope = scope_of(text(json, "scope", "the manifest")?).ok_or_else(|| SdtError::reject(16, "sdt-reject-scope", "scope must start with / or ./"))?;
    let start = text(json, "start_url", "the manifest")?;
    let start_url = scope_of(start).ok_or_else(|| SdtError::reject(16, "sdt-reject-scope", "start_url must start with / or ./"))?;
    if !inside_scope(&start_url, &scope) {
        return Err(SdtError::reject(16, "sdt-reject-scope", format!("start_url {start_url} lies outside the scope {scope}")));
    }
    let sdt = json.get("sdt").filter(|v| v.as_obj().is_some()).ok_or_else(|| SdtError::reject(15, "sdt-reject-member", "the manifest has no object sdt"))?;
    if integer(sdt, "format", "sdt")? != FORMAT {
        return Err(SdtError::reject(20, "sdt-reject-format", "the manifest is of a format this build does not read"));
    }
    ids(sdt, "site_id", &context.site_id, 4)?;
    ids(sdt, "container_id", &context.container_id, 4)?;
    let version = integer(sdt, "version", "sdt")?;
    if version != context.version {
        return Err(SdtError::reject(4, "sdt-reject-version", "the version of the manifest is not the one of the footer"));
    }
    if let Some(crit) = sdt.get("crit") {
        let names = crit.as_arr().filter(|names| names.len() <= 32).ok_or_else(|| SdtError::reject(15, "sdt-reject-member", "crit must be a list of at most 32 names"))?;
        for item in names {
            let word = item.as_str().ok_or_else(|| SdtError::reject(15, "sdt-reject-member", "crit holds a name that is no text"))?;
            if !UNDERSTOOD.contains(&word) {
                return Err(SdtError::reject(20, "sdt-reject-crit-name", format!("the manifest needs {word:?}, which this build does not implement")));
            }
        }
    }
    for refused in REFUSED {
        if sdt.get(refused).is_some() {
            return Err(SdtError::not_in_cut("sdt-not-in-cut", format!("the manifest has {refused:?}, which this first version does not read (CUT.md)")));
        }
    }
    let base = text(sdt, "base", "sdt")?.to_string();
    if base != "any" && base != "/" {
        return Err(SdtError::reject(13, "sdt-reject-base", format!("the site was built for the path {base:?}; this server serves at /")));
    }
    if let Some(found) = sdt.get("block_log2") {
        if found.as_int() != Some(u64::from(context.block_log2)) {
            return Err(SdtError::reject(4, "sdt-reject-version", "block_log2 of the manifest is not the one of the prelude"));
        }
    }
    let epoch = match sdt.get("keys") {
        Some(keys) => u32::try_from(integer(keys, "epoch", "keys")?).map_err(|_| SdtError::reject(15, "sdt-reject-member", "the epoch is too large"))?,
        None => 0,
    };
    if let Some(slash) = sdt.get("trailing_slash") {
        if slash.as_str() != Some("keep") {
            return Err(SdtError::not_in_cut("sdt-not-in-cut", "trailing_slash other than \"keep\" is not read by this first version (CUT.md)"));
        }
    }
    let index = match sdt.get("index") {
        None => vec!["index.html".to_string()],
        Some(list) => {
            let items = list.as_arr().filter(|items| items.len() <= MAX_INDEX_NAMES).ok_or_else(|| SdtError::reject(15, "sdt-reject-member", "index must be a list of at most 8 names"))?;
            let mut names = Vec::new();
            for item in items {
                let word = item.as_str().filter(|w| !w.is_empty() && w.len() <= 255 && !w.contains(['/', '\\']) && !w.chars().any(char::is_control) && *w != "." && *w != "..").ok_or_else(|| SdtError::reject(9, "sdt-reject-path-segment", "an index name is not a plain file name"))?;
                names.push(word.to_string());
            }
            names
        }
    };
    let rows = match sdt.get("files") {
        Some(Json::Arr(rows)) => rows,
        Some(Json::Obj(_)) => return Err(SdtError::not_in_cut("sdt-not-in-cut", "the files are in sealed pages (a large manifest); this first version reads files inline only (CUT.md)")),
        _ => return Err(SdtError::reject(15, "sdt-reject-member", "sdt has no list of files")),
    };
    if rows.len() > limits.entries {
        return Err(SdtError::too_large("entries", "the number of files", rows.len() as u64, limits.entries as u64));
    }
    let files = read_rows(rows, &scope, context, limits)?;
    if let Some(counts) = sdt.get("counts") {
        if counts.get("files").and_then(Json::as_int) != Some(files.len() as u64) || counts.get("blocks").and_then(Json::as_int) != Some(u64::from(context.block_count)) {
            return Err(SdtError::reject(3, "sdt-reject-counts", "the counts of the manifest are not the files and the blocks of the container"));
        }
    }
    let paths: HashSet<&str> = files.iter().map(|row| row.path.as_str()).collect();
    let closure = |what: &str, path: &str| -> Result<()> {
        if paths.contains(path) {
            Ok(())
        } else {
            Err(SdtError::reject(17, "sdt-reject-closure", format!("{what} names {path}, which is no file of the container")))
        }
    };
    let optional_path = |member: &str| -> Result<Option<String>> {
        match sdt.get(member) {
            None => Ok(None),
            Some(value) => {
                let path = value.as_str().ok_or_else(|| SdtError::reject(15, "sdt-reject-member", format!("{member} must be a path")))?;
                closure(member, path)?;
                Ok(Some(path.to_string()))
            }
        }
    };
    let entry = optional_path("entry")?;
    let not_found = optional_path("not_found")?;
    let member = |detail: String| SdtError::reject(15, "sdt-reject-member", detail);
    let mut declared = Declared::default();
    if let Some(value) = sdt.get("requires") {
        declared.requires = app::parse_words(value, "requires", &app::REQUIRES).map_err(member)?;
    }
    if let Some(value) = sdt.get("runtimes") {
        declared.runtimes = app::parse_runtimes(value, true).map_err(member)?;
    }
    if let Some(value) = sdt.get("app") {
        declared.app = Some(app::parse_app(value).map_err(member)?);
    }
    app::check(&declared, &files).map_err(|problem| SdtError::reject(problem.rule, problem.code, problem.detail))?;
    let mut icons = Vec::new();
    if let Some(list) = json.get("icons") {
        for icon in list.as_arr().filter(|l| l.len() <= 16).ok_or_else(|| SdtError::reject(15, "sdt-reject-member", "icons must be a list of at most 16"))? {
            let src = text(icon, "src", "an icon")?;
            let path = scope_of(src).ok_or_else(|| SdtError::reject(17, "sdt-reject-closure", "an icon names a path that is not inside the container"))?;
            closure("an icon", &path)?;
            icons.push(path);
        }
    }
    Ok(Manifest {
        name,
        lang,
        start_url,
        scope,
        site_id: context.site_id,
        container_id: context.container_id,
        version,
        built_at: sdt.get("built_at").and_then(Json::as_int).unwrap_or(0),
        generator: sdt.get("generator").and_then(Json::as_str).unwrap_or("").to_string(),
        base,
        entry,
        not_found,
        index,
        block_log2: context.block_log2,
        block_count: context.block_count,
        epoch,
        icons,
        declared,
        files,
    })
}

fn read_rows(rows: &[Json], scope: &str, context: &Context, limits: &Limits) -> Result<Vec<FileRow>> {
    let mut files = Vec::with_capacity(rows.len());
    let mut seen: HashSet<&str> = HashSet::with_capacity(rows.len());
    let mut folded: HashMap<String, &str> = HashMap::with_capacity(rows.len());
    let mut total = 0u64;
    for row in rows {
        let path = text(row, "path", "a file row")?;
        check_path(path, limits.path_bytes)?;
        if !inside_scope(path, scope) {
            return Err(SdtError::reject(16, "sdt-reject-scope", format!("the path {path} lies outside the scope {scope}")));
        }
        if !seen.insert(path) {
            return Err(SdtError::reject(9, "sdt-reject-path-duplicate", format!("the path {path} is there twice")));
        }
        if let Some(other) = folded.insert(fold(path), path) {
            return Err(SdtError::reject(9, "sdt-reject-path-case", format!("the paths {other} and {path} are one path on a disk that folds case")));
        }
        match text(row, "kind", "a file row")? {
            "file" => {}
            "alias" | "redirect" | "gone" => return Err(SdtError::not_in_cut("sdt-not-in-cut", format!("the row of {path} is of a kind this first version does not read (only \"file\"; CUT.md)"))),
            other => return Err(SdtError::reject(10, "sdt-reject-kind", format!("the row of {path} has the kind {other:?}, which is none of file, alias, redirect, gone"))),
        }
        if let Some(status) = row.get("status") {
            match status.as_int() {
                Some(200) => {}
                Some(204 | 301 | 302 | 303 | 307 | 308 | 404 | 410) => return Err(SdtError::not_in_cut("sdt-not-in-cut", format!("the row of {path} has a status other than 200; this first version serves 200 only (CUT.md)"))),
                _ => return Err(SdtError::reject(10, "sdt-reject-status", format!("the row of {path} has a status outside the list"))),
            }
        }
        for refused in ["headers", "to"] {
            if row.get(refused).is_some() {
                return Err(SdtError::not_in_cut("sdt-not-in-cut", format!("the row of {path} has {refused:?}, which this first version does not read (CUT.md)")));
            }
        }
        let content_type = text(row, "type", "a file row")?;
        if content_type.is_empty() || content_type.len() > 256 || !content_type.bytes().all(|b| (0x20..0x7f).contains(&b)) || !content_type.contains('/') {
            return Err(SdtError::reject(10, "sdt-reject-type", format!("the content type of {path} is not a plain media type")));
        }
        let flag = |name: &str| -> Result<bool> {
            match row.get(name) {
                None => Ok(false),
                Some(value) => value.as_bool().ok_or_else(|| SdtError::reject(15, "sdt-reject-member", format!("{name} of {path} must be true or false"))),
            }
        };
        let bodies = read_bodies(row, path, context, limits)?;
        for body in &bodies {
            total = total.saturating_add(body.length);
        }
        if total > limits.unpacked_bytes {
            return Err(SdtError::cap(
                "unpacked-bytes",
                format!("the files unpack to more than {} (the rows up to {path} add up to {})", bytes_text(limits.unpacked_bytes), bytes_text(total)),
                raise_text(limits.unpacked_bytes, total, Limits::hard().unpacked_bytes, true),
                "",
            ));
        }
        let row_value = FileRow { path: path.to_string(), content_type: content_type.to_string(), bodies, etag: String::new(), hot: flag("hot")?, immutable: flag("immutable")? };
        let identity = row_value.identity().ok_or_else(|| SdtError::not_in_cut("sdt-not-in-cut", format!("the row of {path} has no identity body (an entry stored only compressed; CUT.md)")))?;
        let etag = FileRow::etag_of(&identity.sha256);
        if text(row, "etag", "a file row")? != etag {
            return Err(SdtError::reject(10, "sdt-reject-etag", format!("the etag of {path} is not the hash of its body")));
        }
        files.push(FileRow { etag, ..row_value });
    }
    Ok(files)
}

fn read_bodies(row: &Json, path: &str, context: &Context, limits: &Limits) -> Result<Vec<Body>> {
    let list = row.get("bodies").and_then(Json::as_arr).filter(|l| !l.is_empty() && l.len() <= MAX_BODIES).ok_or_else(|| SdtError::reject(15, "sdt-reject-member", format!("the row of {path} has no list of 1 to {MAX_BODIES} bodies")))?;
    let block_bytes = 1u64 << context.block_log2;
    let mut bodies = Vec::with_capacity(list.len());
    let mut encodings = HashSet::new();
    for body in list {
        let enc = match text(body, "enc", "a body")? {
            "identity" => Enc::Identity,
            "gzip" => Enc::Gzip,
            "br" => Enc::Br,
            other => return Err(SdtError::reject(10, "sdt-reject-enc", format!("the body of {path} has the encoding {other:?}, which is none of identity, gzip, br"))),
        };
        if enc != Enc::Identity {
            return Err(SdtError::not_in_cut("sdt-not-in-cut", format!("the row of {path} has a {} body; compressed variants are not in this first version (CUT.md)", enc.word())));
        }
        if !encodings.insert(enc.word()) {
            return Err(SdtError::reject(10, "sdt-reject-enc", format!("{path} has two bodies with the encoding {}", enc.word())));
        }
        let (block, offset, length) = (integer(body, "block", "a body")?, integer(body, "offset", "a body")?, integer(body, "length", "a body")?);
        let sha256 = unhex::<32>(text(body, "sha256", "a body")?).ok_or_else(|| SdtError::reject(15, "sdt-reject-member", format!("a body of {path} has a hash that is no 64 hexadecimal digits")))?;
        if length > limits.entry_bytes {
            return Err(SdtError::too_large("entry-bytes", &format!("the body of {path}"), length, limits.entry_bytes));
        }
        check_geometry(path, block, offset, length, block_bytes, u64::from(context.block_count))?;
        bodies.push(Body { enc, block, offset, length, sha256 });
    }
    Ok(bodies)
}

/// Rule 11: a block reference inside `block_count`, a small body that stays in its block, a larger
/// body that starts at a block boundary and fits the blocks it says.
fn check_geometry(path: &str, block: u64, offset: u64, length: u64, block_bytes: u64, block_count: u64) -> Result<()> {
    let fail = |why: &str| Err(SdtError::reject(11, "sdt-reject-body", format!("a body of {path}: {why}")));
    if block > MAX_INT || offset > MAX_INT || length > MAX_INT {
        return fail("a number is out of range");
    }
    if length == 0 {
        return if block == 0 && offset == 0 { Ok(()) } else { fail("an empty body is at block 0, offset 0") };
    }
    if length <= block_bytes / 4 {
        if block >= block_count {
            return fail("the block is outside the container");
        }
        if offset.checked_add(length).is_none_or(|end| end > block_bytes) {
            return fail("a small body crosses a block boundary");
        }
    } else {
        if offset != 0 {
            return fail("a body over a quarter of a block starts at a block boundary");
        }
        let blocks = length.div_ceil(block_bytes);
        if block.checked_add(blocks).is_none_or(|end| end > block_count) {
            return fail("the body does not fit the blocks it names");
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "manifest_test.rs"]
mod tests;
