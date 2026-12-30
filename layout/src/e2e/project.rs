//! `AzBuilder` projects: a folder on disk that the builder UI browses, edits
//! and saves into (the `project_*` ops).
//!
//! The builder UI (`dll/src/desktop/shell2/common/debugger/debugger-project.js`)
//! shows the folder as a Qt-Creator-style project tree with an editor; this
//! module is the only code that touches the folder. A project is:
//!
//! ```text
//! <root>/azul-project.json               manifest {format, version, name}
//! <root>/document.json                   the builder document (no uids)
//! <root>/components/<library>/<name>.json   one file per user component
//! <root>/styles/**/*.css                 stylesheets, mounted in path order
//! <root>/tests/*.json                    E2E tests, one per file
//! <root>/snapshots/*.json                app-state snapshots
//! <root>/export/<language>/…             exported code
//! ```
//!
//! **Confinement.** Every path an op takes is RELATIVE to the root. A path
//! with `..`, an absolute path, a NUL byte, and a path that — through a
//! symlink — really leads outside the (canonical) root are refused before
//! anything is read or written; a zip is checked entry by entry before its
//! first byte is written. `\` counts as a separator, so `a\..\..\x` is a `..`
//! path on every OS.
//!
//! **What is there already.** A zip that holds files of the same name, and a
//! project whose components or document differ from those in the window,
//! change nothing until the call says `replace` (`replace.rs`). Saving does the
//! same when a file is not the one that this window loaded or saved last.
//!
//! **Live files.** Writing a file the builder uses applies it: a stylesheet
//! under `styles/` re-mounts the document with the new CSS, a component file
//! re-registers the component (every instance on screen updates), and
//! `document.json` loads the document. A file that does not apply is still
//! SAVED — it is the user's text — and the answer says why it did not apply.

use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap},
    fmt::Write as _,
    path::{Path, PathBuf},
};

use azul_core::{
    styled_dom::StyledDom,
    xml::{
        ComponentDataFieldVec, ComponentDataModel, ComponentDef, ComponentDefVec, ComponentId,
        ComponentLibrary, ComponentLibraryVec, ComponentMap, ComponentSource,
    },
};
use azul_css::AzString;
use serde_json::{json, Value};

use super::{
    builder::{self, BuilderDocument, BuilderReply, BuilderSession, Remount},
    names,
    replace::{put_all, save_all, Content, NewFile, Outcome, Replace, SavedFile, ASIDE},
};
use crate::{
    settings::PlatformEnv,
    zip::{components_below, names_a_file_on_windows, PathRefusal, ZipReadConfig, ZipReadError},
};

/// The manifest file at the project root.
pub(super) const MANIFEST: &str = "azul-project.json";
/// The builder document.
pub(super) const DOCUMENT: &str = "document.json";
const COMPONENTS: &str = "components";
const STYLES: &str = "styles";
/// The folders a new project starts with.
static SKELETON: &[&str] = &["components", "styles", "tests", "snapshots"];
/// Never listed, zipped, unpacked or walked into.
static SKIP: &[&str] = &[".git", "target", "node_modules", ".DS_Store"];

const MANIFEST_FORMAT: &str = "azul-project";
const COMPONENT_FORMAT: &str = "azul-component";

/// Largest file `project_read_file` answers with.
const MAX_READ: u64 = 8 * 1024 * 1024;
/// Largest file `project_write_file` / a zip entry writes.
const MAX_WRITE: usize = 16 * 1024 * 1024;
/// Largest project `project_export_zip` packs / an import unpacks.
const MAX_ARCHIVE: u64 = 256 * 1024 * 1024;
const MAX_TREE_ENTRIES: usize = 5000;
const MAX_TREE_DEPTH: usize = 16;

// ===========================================================================
// The ops
// ===========================================================================

/// One `project_*` op, as `full.rs` hands it over.
#[derive(Debug, Clone, Copy)]
pub(super) enum ProjectOp<'a> {
    Info,
    Open {
        path: &'a str,
        create: bool,
    },
    Close {
        /// Whether it closes although the window has something in it that is in no file as it is now.
        replace: Replace,
    },
    List,
    Read {
        path: &'a str,
    },
    Write {
        path: &'a str,
        content: &'a str,
        encoding: Option<&'a str>,
    },
    Create {
        path: &'a str,
        directory: bool,
        content: Option<&'a str>,
    },
    Rename {
        from: &'a str,
        to: &'a str,
    },
    Delete {
        path: &'a str,
    },
    Save {
        /// What the page has of its own.
        files: &'a [PageFile],
        /// Only `files`, and nothing of the window.
        only_files: bool,
        replace: Replace,
    },
    Load {
        replace: Replace,
        /// What the page would lose of its own.
        also: &'a [String],
    },
    ExportZip,
    ImportZip {
        data: &'a str,
        replace: Replace,
    },
}

/// A file of the project as the page has it: an open tab, a test, a snapshot.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct PageFile {
    pub path: String,
    pub content: String,
    /// What was in it when the page loaded or saved it last.
    #[serde(default)]
    pub was: Option<String>,
}

/// Run one op. The answer is the JSON for the UI plus what the window must
/// show afterwards (a stylesheet, component or document that changed
/// re-mounts the builder document).
///
/// # Errors
/// No project open (except `project_info` / `project_open`), a refused path,
/// an I/O error, a malformed file or archive.
pub(super) fn handle(
    op: ProjectOp<'_>,
    project: &mut ProjectSession,
    builder: &mut BuilderSession,
    map: &mut ComponentMap,
    live: Option<&StyledDom>,
    platform: &PlatformEnv,
) -> Result<Outcome<BuilderReply>, String> {
    let keep = |json: Value| BuilderReply {
        json,
        remount: Remount::Keep,
    };
    let reply = match op {
        ProjectOp::Info => {
            let mut json = project.info_json();
            json["with_rust"] = json!(with_rust(map));
            json["rust_not_saved"] = json!(project.rust_not_saved(map));
            Ok(keep(json))
        }
        ProjectOp::Open { path, create } => {
            let created = project.open(path, create, platform)?;
            let remount = project.apply_stylesheets(builder, map);
            let mut json = project.info_json();
            json["created"] = json!(created);
            Ok(BuilderReply { json, remount })
        }
        ProjectOp::Close { replace } => {
            if let Some(question) = replace.question(project.not_saved(builder, map)) {
                return Ok(Outcome::WouldReplace(question));
            }
            project.root = None;
            project.known.clear();
            let remount = builder.set_project_stylesheet(map, String::new());
            Ok(BuilderReply {
                json: project.info_json(),
                remount,
            })
        }
        ProjectOp::List => {
            let root = project.root()?;
            Ok(keep(json!({
                "root": root.display().to_string(),
                "name": project.name(),
                "tree": tree(root),
            })))
        }
        ProjectOp::Read { path } => project.read_file(path).map(keep),
        ProjectOp::Write {
            path,
            content,
            encoding,
        } => {
            let (norm, size) = project.write_file(path, content, encoding)?;
            Ok(project.apply_written(&norm, content, builder, map).reply(&norm, size))
        }
        ProjectOp::Create {
            path,
            directory,
            content,
        } => {
            let json = project.create(path, directory, content)?;
            let remount = project.apply_stylesheets(builder, map);
            Ok(BuilderReply { json, remount })
        }
        ProjectOp::Rename { from, to } => {
            let json = project.rename(from, to)?;
            let remount = project.apply_stylesheets(builder, map);
            Ok(BuilderReply { json, remount })
        }
        ProjectOp::Delete { path } => {
            let json = project.delete(path)?;
            let remount = project.apply_stylesheets(builder, map);
            Ok(BuilderReply { json, remount })
        }
        ProjectOp::Save { files, only_files, replace } => return project.save(files, only_files, replace, builder, map, live),
        ProjectOp::Load { replace, also } => return project.load(builder, map, replace, also),
        ProjectOp::ExportZip => project.export_zip().map(keep),
        ProjectOp::ImportZip { data, replace } => match project.import_zip(data, replace)? {
            Outcome::WouldReplace(question) => return Ok(Outcome::WouldReplace(question)),
            Outcome::Done(json) => {
                let remount = project.apply_stylesheets(builder, map);
                Ok(BuilderReply { json, remount })
            }
        },
    };
    reply.map(Outcome::Done)
}

// ===========================================================================
// The session
// ===========================================================================

/// This window's open project (one per window, like the builder document).
#[derive(Debug, Default)]
pub(super) struct ProjectSession {
    /// The CANONICAL root folder; every resolved path must stay under it.
    root: Option<PathBuf>,
    /// By its canonical path, each file that the window would save something into and has loaded or saved.
    known: HashMap<PathBuf, Known>,
    /// By `library:name`, the Rust that was typed into "Edit `render_fn`". It is in the component file, except for a component of the
    /// program ([`builder::fits_in_a_file`]).
    typed: HashMap<String, Content>,
}

/// What the window knows of a file since it loaded or saved it.
#[derive(Debug, Clone, Copy)]
struct Known {
    /// What was in the file; `None` when the window does not have all of that.
    file: Option<Content>,
    /// What the window would have saved into it at that time: with something else now it has changes of its own.
    window: Content,
}

/// What writing a file did beyond writing it.
struct Applied {
    what: Option<&'static str>,
    error: Option<String>,
    document: Option<Value>,
    remount: Remount,
}

impl Applied {
    /// The answer for the file `path`.
    fn reply(self, path: &str, size: usize) -> BuilderReply {
        let mut json = json!({
            "path": path,
            "size": size,
            "written": true,
            "applied": self.what,
        });
        if let Some(e) = self.error {
            json["apply_error"] = json!(e);
        }
        if let Some(doc) = self.document {
            json["document"] = doc;
        }
        BuilderReply { json, remount: self.remount }
    }
}

impl ProjectSession {
    fn root(&self) -> Result<&Path, String> {
        self.root
            .as_deref()
            .ok_or_else(|| "no project is open; open a folder first (project_open)".to_string())
    }

    /// The canonical folder of the open project.
    pub(super) fn folder(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    /// The manifest's `name`, else the folder's name.
    pub(super) fn name(&self) -> String {
        let Some(root) = self.root.as_deref() else {
            return String::new();
        };
        std::fs::read_to_string(root.join(MANIFEST))
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .and_then(|m| m.get("name").and_then(Value::as_str).map(str::to_string))
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| folder_name(root))
    }

    fn info_json(&self) -> Value {
        let cwd = std::env::current_dir().unwrap_or_default();
        let mut info = json!({
            "open": self.root.is_some(),
            "cwd": cwd.display().to_string(),
            "suggested": cwd.join("AzBuilderProject").display().to_string(),
        });
        if let Some(root) = self.root.as_deref() {
            let manifest = std::fs::read_to_string(root.join(MANIFEST))
                .ok()
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .unwrap_or(Value::Null);
            info["root"] = json!(root.display().to_string());
            info["name"] = json!(self.name());
            info["manifest"] = manifest;
            info["tree"] = tree(root);
        }
        info
    }

    /// Open `path` (absolute, `~/…`, or relative to the working directory). `~` is the home folder
    /// `platform` names. `create`: make the folder if it is missing and give it the project
    /// skeleton. Answers whether the manifest was written now.
    fn open(&mut self, path: &str, create: bool, platform: &PlatformEnv) -> Result<bool, String> {
        let raw = path.trim();
        if raw.is_empty() {
            return Err("name the project folder to open".to_string());
        }
        if raw.contains('\0') {
            return Err(format!("{raw:?} contains a NUL byte"));
        }
        let mut p = expand_home(raw, platform);
        if !p.is_absolute() {
            let cwd = std::env::current_dir()
                .map_err(|e| format!("cannot read the working directory: {e}"))?;
            p = cwd.join(p);
        }
        if !p.exists() {
            if !create {
                return Err(format!(
                    "no folder at {} (open it with \"create\": true to start a new project there)",
                    p.display()
                ));
            }
            std::fs::create_dir_all(&p)
                .map_err(|e| format!("cannot create {}: {e}", p.display()))?;
        }
        if !p.is_dir() {
            return Err(format!("{} is a file, not a folder", p.display()));
        }
        let root = p
            .canonicalize()
            .map_err(|e| format!("cannot open {}: {e}", p.display()))?;
        let mut created = false;
        if create {
            for dir in SKELETON {
                std::fs::create_dir_all(root.join(dir))
                    .map_err(|e| format!("cannot create {dir}/ in the project: {e}"))?;
            }
            if !root.join(MANIFEST).exists() {
                write_json(&root.join(MANIFEST), &new_manifest(&root))?;
                created = true;
            }
        }
        if self.root.as_ref() != Some(&root) {
            // (what the window holds of another project is not what it loaded from this one)
            self.known.clear();
        }
        self.root = Some(root);
        Ok(created)
    }

    /// `rel` as a path inside the root: `(path, normalised rel)`. The empty
    /// path (also `.`) names the root itself.
    ///
    /// # Errors
    /// No project open, a `..`, an absolute path, a NUL byte, or a path that
    /// really leads outside the root (a symlink on the way).
    fn resolve(&self, rel: &str) -> Result<(PathBuf, String), String> {
        let root = self.root()?;
        let parts = rel_components(rel)?;
        let mut path = root.to_path_buf();
        for p in &parts {
            path.push(p);
        }
        ensure_inside(root, &path, rel)?;
        Ok((path, parts.join("/")))
    }

    /// The file that `rel` really is, links followed: `(path, normalised rel, what is in it)`, the last one `None` when it is not there.
    fn file_there(&self, rel: &str) -> Result<(PathBuf, String, Option<Content>), String> {
        let (path, norm) = self.resolve(rel)?;
        if norm.is_empty() {
            return Err("the project root is a folder; name a file to write".to_string());
        }
        if std::fs::symlink_metadata(&path).is_err() {
            return Ok((path, norm, None));
        }
        let unread = |e: std::io::Error| format!("cannot read {norm:?}: {e}");
        let path = path.canonicalize().map_err(unread)?;
        if path.is_dir() {
            return Err(format!("{norm:?} is a folder, not a file"));
        }
        let there = Content::of(&std::fs::read(&path).map_err(unread)?);
        Ok((path, norm, Some(there)))
    }

    /// The window took over what it would now save as `now` into `rel`. `read`: the files that this came from, by their canonical path.
    /// That can be another file than `rel`: a copy of a component file still has the name of the first one in it.
    fn remember(&mut self, (rel, now): &(String, Value), read: &HashMap<PathBuf, (Value, Content)>) {
        if let (Ok((path, _, _)), Ok(text)) = (self.file_there(rel), json_text(now)) {
            let file = read.get(&path).filter(|(json, _)| holds(now, json)).map(|(_, content)| *content);
            self.known.insert(path, Known { file, window: Content::of(text.as_bytes()) });
        }
    }

    /// `source` was typed into "Edit `render_fn`" of this component.
    pub(super) fn typed_render_fn(&mut self, library: &str, name: &str, source: &str) {
        self.typed.insert(format!("{library}:{name}"), Content::of(source.as_bytes()));
    }

    /// Whether this is a component of the program that still has the Rust that was typed into it. Its file does not have that: the
    /// function that draws it is in the program.
    fn has_typed_rust(&self, library: &str, def: &ComponentDef) -> bool {
        let typed = self.typed.get(&format!("{library}:{}", def.id.name.as_str()));
        let is_typed = |source: &AzString| typed == Some(&Content::of(source.as_str().as_bytes()));
        !builder::fits_in_a_file(def) && def.render_fn_source.as_ref().is_some_and(is_typed)
    }

    /// What the window has that is in no file as it is now: its document, and its components as `library:name`.
    pub(super) fn not_saved(&self, builder: &BuilderSession, map: &ComponentMap) -> Vec<String> {
        let known = |rel: &str| self.file_there(rel).ok().and_then(|(path, _, _)| self.known.get(&path)).map(|known| known.window);
        let is_saved = |rel: &str, now: &Value| json_text(now).is_ok_and(|text| known(rel) == Some(Content::of(text.as_bytes())));
        let mut names = Vec::new();
        if builder.has_work_in_its_document() {
            let (rel, now) = document_file(builder, None);
            if !is_saved(&rel, &now) {
                names.push(DOCUMENT.to_string());
            }
        }
        for lib in map.libraries.as_ref().iter().filter(|lib| lib.modifiable) {
            let library = lib.name.as_str();
            for def in lib.components.as_ref() {
                let rel = component_path(library, def.id.name.as_str());
                // (a component of the program that nobody has changed comes back with the program)
                let only_here = if builder::fits_in_a_file(def) || known(&rel).is_some() {
                    !is_saved(&rel, &component_file_json(library, def)) || self.has_typed_rust(library, def)
                } else {
                    self.has_typed_rust(library, def)
                };
                if only_here {
                    names.push(format!("{library}:{}", def.id.name.as_str()));
                }
            }
        }
        names
    }

    /// The components whose Rust no file takes, as `library:name`.
    fn rust_not_saved(&self, map: &ComponentMap) -> Vec<String> {
        let mut names = Vec::new();
        for lib in map.libraries.as_ref().iter().filter(|lib| lib.modifiable) {
            let library = lib.name.as_str();
            let typed = lib.components.as_ref().iter().filter(|def| self.has_typed_rust(library, def));
            names.extend(typed.map(|def| format!("{library}:{}", def.id.name.as_str())));
        }
        names
    }

    /// The window has nothing to do with the saved document any more (`builder_reset`).
    pub(super) fn forget_the_document(&mut self) {
        if let Ok((path, _, _)) = self.file_there(DOCUMENT) {
            self.known.remove(&path);
        }
    }

    /// What the text of an open tab for the file `norm` would replace in the window that was changed there since it was loaded or saved.
    fn changed_in_the_window(&self, norm: &str, content: &str, builder: &BuilderSession, map: &ComponentMap) -> Option<String> {
        // (what is not JSON, or no component or document, is not taken over)
        let json = serde_json::from_str::<Value>(content).ok()?;
        let (name, now) = if norm == DOCUMENT {
            let new = BuilderDocument::from_file_json(&json).ok()?;
            let lost = builder.would_lose_its_document(&new);
            lost.then(|| ("the document in the window".to_string(), document_file(builder, None)))?
        } else if is_component_file(norm) {
            let (library, new) = read_component(&json, component_path_names(norm)).ok()?;
            let name = new.id.name.as_str();
            let there = component_there(map, &library, name)?;
            in_place_of(&library, there, &new)?;
            if self.has_typed_rust(&library, there) {
                return Some(format!("the Rust code of {library}:{name} in the window"));
            }
            (format!("{library}:{name} in the window"), component_file(map, &library, name)?)
        } else {
            return None;
        };
        let (path, _, _) = self.file_there(&now.0).ok()?;
        let text = json_text(&now.1).ok()?;
        let known = self.known.get(&path).map(|known| known.window);
        (known != Some(Content::of(text.as_bytes()))).then_some(name)
    }

    fn read_file(&self, rel: &str) -> Result<Value, String> {
        let (path, norm) = self.resolve(rel)?;
        if norm.is_empty() {
            return Err("the project root is a folder, not a file".to_string());
        }
        let meta = std::fs::metadata(&path).map_err(|e| format!("cannot read {norm:?}: {e}"))?;
        if meta.is_dir() {
            return Err(format!("{norm:?} is a folder, not a file"));
        }
        if meta.len() > MAX_READ {
            return Err(format!(
                "{norm:?} is {} bytes; the editor opens files up to {MAX_READ} bytes",
                meta.len()
            ));
        }
        let bytes = std::fs::read(&path).map_err(|e| format!("cannot read {norm:?}: {e}"))?;
        let size = bytes.len();
        Ok(match String::from_utf8(bytes) {
            Ok(text) => json!({ "path": norm, "size": size, "binary": false, "content": text }),
            Err(e) => json!({
                "path": norm,
                "size": size,
                "binary": true,
                "encoding": "base64",
                "content": crate::callbacks::base64_encode(e.as_bytes()),
            }),
        })
    }

    /// Write `content` (UTF-8 text, or `encoding: "base64"`), creating the
    /// folders on the way. Answers `(normalised path, bytes written)`.
    fn write_file(
        &self,
        rel: &str,
        content: &str,
        encoding: Option<&str>,
    ) -> Result<(String, usize), String> {
        let (path, norm) = self.resolve(rel)?;
        if norm.is_empty() {
            return Err("the project root is a folder; name a file to write".to_string());
        }
        if path.is_dir() {
            return Err(format!("{norm:?} is a folder, not a file"));
        }
        let bytes = match encoding {
            None | Some("utf-8" | "utf8" | "text") => content.as_bytes().to_vec(),
            Some("base64") => decode_base64(content)?,
            Some(other) => {
                return Err(format!(
                    "unknown encoding {other:?} (\"utf-8\" or \"base64\")"
                ))
            }
        };
        write_bytes(&path, &norm, &bytes, Over::TheOldFile)?;
        Ok((norm, bytes.len()))
    }

    fn create(&self, rel: &str, directory: bool, content: Option<&str>) -> Result<Value, String> {
        let (path, norm) = self.resolve(rel)?;
        if norm.is_empty() {
            return Err("the project root already exists".to_string());
        }
        if std::fs::symlink_metadata(&path).is_ok() {
            return Err(format!("{norm:?} already exists"));
        }
        if directory {
            std::fs::create_dir_all(&path).map_err(|e| format!("cannot create {norm:?}: {e}"))?;
        } else {
            write_bytes(&path, &norm, content.unwrap_or("").as_bytes(), Over::NoFile)?;
        }
        Ok(json!({ "path": norm, "kind": if directory { "dir" } else { "file" } }))
    }

    fn rename(&self, from: &str, to: &str) -> Result<Value, String> {
        let (src, from_n) = self.resolve(from)?;
        let (dst, to_n) = self.resolve(to)?;
        if from_n.is_empty() || to_n.is_empty() {
            return Err("the project root itself cannot be renamed".to_string());
        }
        if std::fs::symlink_metadata(&src).is_err() {
            return Err(format!("{from_n:?} does not exist"));
        }
        if std::fs::symlink_metadata(&dst).is_ok() {
            return Err(format!("{to_n:?} already exists"));
        }
        if to_n.starts_with(&format!("{from_n}/")) {
            return Err(format!("{from_n:?} cannot move into itself"));
        }
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create the folder for {to_n:?}: {e}"))?;
        }
        std::fs::rename(&src, &dst)
            .map_err(|e| format!("cannot rename {from_n:?} to {to_n:?}: {e}"))?;
        Ok(json!({ "from": from_n, "to": to_n }))
    }

    fn delete(&self, rel: &str) -> Result<Value, String> {
        let (path, norm) = self.resolve(rel)?;
        if norm.is_empty() {
            return Err("the project root itself cannot be deleted".to_string());
        }
        let meta =
            std::fs::symlink_metadata(&path).map_err(|_| format!("{norm:?} does not exist"))?;
        // `remove_dir_all` removes a symlink inside the folder, never what it
        // points at.
        let removed = if meta.is_dir() {
            std::fs::remove_dir_all(&path)
        } else {
            std::fs::remove_file(&path)
        };
        removed.map_err(|e| format!("cannot delete {norm:?}: {e}"))?;
        Ok(json!({ "path": norm, "deleted": true }))
    }

    // ── live files ──

    /// Every `styles/**/*.css`, in path order, as one stylesheet.
    fn read_stylesheets(&self) -> (String, Vec<String>) {
        let Some(root) = self.root.as_deref() else {
            return (String::new(), Vec::new());
        };
        let mut files = Vec::new();
        collect_files(&root.join(STYLES), STYLES, 0, &mut files);
        files.retain(|(rel, _)| rel.to_ascii_lowercase().ends_with(".css"));
        files.sort();
        let mut css = String::new();
        let mut names = Vec::new();
        for (rel, path) in files {
            if let Ok(text) = std::fs::read_to_string(&path) {
                let _ = writeln!(css, "/* {rel} */");
                css.push_str(&text);
                css.push('\n');
                names.push(rel);
            }
        }
        (css, names)
    }

    /// Re-read the stylesheets and hand them to the builder (a remount if
    /// they changed and the document is on screen).
    fn apply_stylesheets(&self, builder: &mut BuilderSession, map: &ComponentMap) -> Remount {
        let (css, _) = self.read_stylesheets();
        builder.set_project_stylesheet(map, css)
    }

    // `lower` is `norm` with its case folded on the first line: the suffix tests are case-blind already,
    // and `Path::extension` would answer differently for a file named `.css`.
    #[allow(clippy::case_sensitive_file_extension_comparisons)]
    fn apply_written(
        &mut self,
        norm: &str,
        content: &str,
        builder: &mut BuilderSession,
        map: &mut ComponentMap,
    ) -> Applied {
        let lower = norm.to_ascii_lowercase();
        let mut applied = Applied {
            what: None,
            error: None,
            document: None,
            remount: Remount::Keep,
        };
        if lower.starts_with("styles/") && lower.ends_with(".css") {
            applied.what = Some("stylesheet");
            applied.remount = self.apply_stylesheets(builder, map);
        } else if is_component_file(norm) {
            match serde_json::from_str::<Value>(content)
                .map_err(|e| format!("not JSON: {e}"))
                .and_then(|v| Ok((apply_component(map, &v, component_path_names(norm))?, v)))
            {
                Ok(((library, name), v)) => {
                    if let Some(now) = component_file(map, &library, &name) {
                        self.remember(&now, &self.one_read(norm, content, v));
                    }
                    applied.what = Some("component");
                    applied.remount = builder
                        .remount_xml(map)
                        .map_or(Remount::Keep, Remount::Mount);
                }
                Err(e) => applied.error = Some(e),
            }
        } else if norm == DOCUMENT {
            match serde_json::from_str::<Value>(content)
                .map_err(|e| format!("not JSON: {e}"))
                .and_then(|v| Ok((BuilderDocument::from_file_json(&v)?, v)))
            {
                Ok((doc, v)) => {
                    let reply = builder.load_document(map, doc);
                    self.remember(&document_file(builder, None), &self.one_read(norm, content, v));
                    applied.what = Some("document");
                    applied.document = Some(reply.json);
                    applied.remount = reply.remount;
                }
                Err(e) => applied.error = Some(e),
            }
        }
        applied
    }

    /// The file `norm` with the text `content`, which is `json`, as [`Self::remember`] takes it.
    fn one_read(&self, norm: &str, content: &str, json: Value) -> HashMap<PathBuf, (Value, Content)> {
        let there = self.file_there(norm).ok();
        there.map(|(path, _, _)| (path, (json, Content::of(content.as_bytes())))).into_iter().collect()
    }

    // ── save / load ──

    /// Saves what the page has (`from_page`, open tabs first) and what the window has: its document or, before the first edit, what it
    /// shows, and every component. What is typed in a tab goes before what the window has for the same file. A file that is not what this
    /// window loaded or saved last is replaced only after a yes.
    fn save(
        &mut self,
        from_page: &[PageFile],
        only_files: bool,
        replace: Replace,
        builder: &mut BuilderSession,
        map: &mut ComponentMap,
        live: Option<&StyledDom>,
    ) -> Result<Outcome<BuilderReply>, String> {
        let root = self.root()?.to_path_buf();
        let mut errors: Vec<String> = Vec::new();
        let mut files: Vec<SavedFile<'_>> = Vec::new();
        let mut changed: Vec<String> = Vec::new();
        for file in from_page {
            let (path, name, there) = self.file_there(&file.path)?;
            if let Some(first) = files.iter().find(|other| is_one_file(&other.path, &path)) {
                if first.text != file.content {
                    errors.push(format!("{name}: two different texts go into this file, and the first one was saved"));
                }
                continue;
            }
            changed.extend(self.changed_in_the_window(&name, &file.content, builder, map));
            let known = file.was.as_deref().map(|was| Content::of(was.as_bytes()));
            files.push(SavedFile { path, name, text: Cow::Borrowed(&file.content), there, known });
        }
        let of_page = files.len();
        if !only_files {
            let typed: Vec<String> = self.rust_not_saved(map);
            for (rel, json) in files_of_the_window(&root, builder, map, live, &mut errors) {
                let text = json_text(&json)?;
                let (path, name, there) = self.file_there(&rel)?;
                // (the template in the file would be gone, and the Rust that took its place would not be in it)
                let has_typed_rust = typed.iter().filter_map(|key| key.split_once(':')).any(|(library, name)| component_path(library, name) == rel);
                if has_typed_rust && read_json(&path).is_ok_and(|(file, _)| file["template"].is_string()) {
                    continue;
                }
                if let Some(at) = files.iter().position(|other| is_one_file(&other.path, &path)) {
                    if at >= of_page {
                        errors.push(format!("{rel} was not saved: another component has the same file name"));
                    }
                    continue;
                }
                let known = self.known.get(&path).and_then(|known| known.file);
                files.push(SavedFile { path, name, text: Cow::Owned(text), there, known });
            }
        }
        if let Some(large) = files.iter().find(|file| file.text.len() > MAX_WRITE) {
            return Err(format!("{:?} is larger than {MAX_WRITE} bytes; nothing was changed", large.name));
        }
        match save_all(&root, &files, changed, replace)? {
            Outcome::WouldReplace(question) => return Ok(Outcome::WouldReplace(question)),
            Outcome::Done(()) => {}
        }

        let (of_page, of_window) = files.split_at(of_page);
        for file in of_window {
            if let Ok((path, _, _)) = self.file_there(&file.name) {
                let text = Content::of(file.text.as_bytes());
                self.known.insert(path, Known { file: Some(text), window: text });
            }
        }
        let mut remount = Remount::Keep;
        let mut applied: Vec<Value> = Vec::new();
        for file in of_page {
            let reply = self.apply_written(&file.name, &file.text, builder, map).reply(&file.name, file.text.len());
            applied.push(reply.json);
            if !matches!(reply.remount, Remount::Keep) {
                remount = reply.remount;
            }
        }
        let written: Vec<&str> = files.iter().map(|file| file.name.as_str()).collect();
        Ok(Outcome::Done(BuilderReply {
            json: json!({
                "written": written,
                "files": applied,
                "errors": errors,
                "with_rust": with_rust(map),
                "rust_not_saved": self.rust_not_saved(map),
                "tree": tree(&root),
            }),
            remount,
        }))
    }

    /// Components first (the document uses them), then the stylesheets,
    /// then the document — which takes the window over. All files are read
    /// before anything in the window changes.
    fn load(
        &mut self,
        builder: &mut BuilderSession,
        map: &mut ComponentMap,
        replace: Replace,
        also: &[String],
    ) -> Result<Outcome<BuilderReply>, String> {
        let root = self.root()?.to_path_buf();
        let mut errors: Vec<String> = Vec::new();

        let mut files = Vec::new();
        collect_files(&root.join(COMPONENTS), COMPONENTS, 0, &mut files);
        files.retain(|(rel, _)| rel.to_ascii_lowercase().ends_with(".json"));
        files.sort();
        let mut read: HashMap<PathBuf, (Value, Content)> = HashMap::new();
        let mut found: Vec<(String, String, ComponentDef)> = Vec::new();
        for (rel, path) in files {
            match read_json(&path).and_then(|(v, content)| Ok((read_component(&v, component_path_names(&rel))?, (v, content)))) {
                Ok(((library, def), file)) => {
                    read.insert(path, file);
                    found.push((rel, library, def));
                }
                Err(e) => errors.push(format!("{rel}: {e}")),
            }
        }
        let doc_path = root.join(DOCUMENT);
        let mut new_document = None;
        if doc_path.is_file() {
            match read_json(&doc_path).and_then(|(v, content)| Ok((BuilderDocument::from_file_json(&v)?, (v, content)))) {
                Ok((doc, file)) => {
                    read.insert(doc_path, file);
                    new_document = Some(doc);
                }
                Err(e) => errors.push(format!("{DOCUMENT}: {e}")),
            }
        }

        let mut there = components_replaced(map, found.iter().map(|(_, library, def)| (library.as_str(), def)));
        if new_document.as_ref().is_some_and(|doc| builder.would_lose_its_document(doc)) {
            there.insert(0, DOCUMENT.to_string());
        }
        there.extend_from_slice(also);
        if let Some(question) = replace.question(there) {
            return Ok(Outcome::WouldReplace(question));
        }

        let mut components: Vec<String> = Vec::new();
        let mut file_of: HashMap<String, String> = HashMap::new();
        for (rel, library, def) in found {
            let key = def.id.qualified_name();
            let name = def.id.name.clone();
            match upsert_component(map, &library, def) {
                Ok(()) => {
                    if let Some(now) = component_file(map, &library, name.as_str()) {
                        self.remember(&now, &read);
                    }
                    if let Some(other) = file_of.insert(key.clone(), rel.clone()) {
                        errors.push(format!("{other}: {key} is also in {rel}, and the window has that one"));
                    }
                    components.push(key);
                }
                Err(e) => errors.push(format!("{rel}: {e}")),
            }
        }

        let (css, stylesheets) = self.read_stylesheets();
        let mut remount = builder.set_project_stylesheet(map, css);

        let mut document = Value::Null;
        if let Some(doc) = new_document {
            let reply = builder.load_document(map, doc);
            self.remember(&document_file(builder, None), &read);
            document = reply.json;
            remount = reply.remount;
        }
        // Components changed under a document that stays: show them.
        if matches!(remount, Remount::Keep) && !components.is_empty() {
            if let Some(xml) = builder.remount_xml(map) {
                remount = Remount::Mount(xml);
            }
        }

        Ok(Outcome::Done(BuilderReply {
            json: json!({
                "document": document,
                "components": components,
                "stylesheets": stylesheets,
                "errors": errors,
                "with_rust": with_rust(map),
                "rust_not_saved": self.rust_not_saved(map),
            }),
            remount,
        }))
    }

    // ── zip ──

    fn export_zip(&self) -> Result<Value, String> {
        let root = self.root()?;
        let mut files = Vec::new();
        collect_files(root, "", 0, &mut files);
        files.sort();
        let mut total: u64 = 0;
        let mut entries: Vec<(String, Vec<u8>)> = Vec::with_capacity(files.len());
        for (rel, path) in files {
            let bytes = std::fs::read(&path).map_err(|e| format!("cannot read {rel:?}: {e}"))?;
            total += bytes.len() as u64;
            if total > MAX_ARCHIVE {
                return Err(format!(
                    "the project is larger than {MAX_ARCHIVE} bytes; zip it outside AzBuilder"
                ));
            }
            entries.push((rel, bytes));
        }
        let count = entries.len();
        let bytes =
            crate::zip::zip_create_from_files(entries, &crate::zip::ZipWriteConfig::default())
                .map_err(|e| format!("cannot build the zip: {e}"))?;
        let stem: String = self
            .name()
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '-'
                }
            })
            .collect();
        Ok(json!({
            "download_url": format!(
                "data:application/zip;base64,{}",
                crate::callbacks::base64_encode(&bytes)
            ),
            "filename": format!("{}.zip", if stem.is_empty() { "project" } else { stem.as_str() }),
            "size_bytes": bytes.len(),
            "file_count": count,
        }))
    }

    /// Where an entry of a zip goes in this project. Names that differ only in
    /// capital letters are one file or folder on a Mac and on Windows, so they
    /// are one here, and the name on the disk stays.
    fn place_of(&self, rel: &str, disk: &mut NamesOnDisk) -> Result<Place, String> {
        let root = self.root()?;
        let mut dir = root.to_path_buf();
        let mut parts = rel_components(rel)?;
        if parts.iter().any(|part| is_skipped(part)) {
            return Ok(Place::Skipped);
        }
        for part in &mut parts {
            if let Some(name) = disk.name_in(&dir, part) {
                *part = name;
            }
            dir.push(&*part);
        }
        // (a link on the way can lead out under the name it has on the disk)
        let (path, norm) = self.resolve(&parts.join("/"))?;
        // (nor into one of the skipped folders, or under a short name of Windows)
        let real = ensure_inside(root, &path, &norm)?;
        if real.strip_prefix(root).unwrap_or(&real).iter().any(|part| is_skipped(&part.to_string_lossy())) {
            return Ok(Place::Skipped);
        }
        for above in path.ancestors().skip(1).take_while(|above| above.starts_with(root)) {
            if above.is_file() {
                return Err(format!("{} is a file in the project", above.strip_prefix(root).unwrap_or(above).display()));
            }
        }
        if std::fs::symlink_metadata(&path).is_err() {
            return Ok(Place::At { path, norm, there: false });
        }
        // a link is followed: what it leads to is replaced, not the link
        let path = path.canonicalize().map_err(|e| format!("cannot read {norm:?}: {e}"))?;
        Ok(Place::At { path, norm, there: true })
    }

    /// Unpack a zip (base64 or a `data:` URI) into the project. Every entry
    /// is checked first; one refused entry refuses the archive and nothing
    /// is written, nor while a file of the same name is there and nobody was
    /// asked. A single top-level folder holding the manifest (a project
    /// zipped with its folder) is stripped.
    fn import_zip(&self, data: &str, replace: Replace) -> Result<Outcome<Value>, String> {
        let root = self.root()?.to_path_buf();
        let b64 = match data.trim().split_once(',') {
            Some((head, rest)) if head.starts_with("data:") => rest,
            _ => data.trim(),
        };
        let bytes = decode_base64(b64)?;
        // Our own entry check below is the one that counts (it follows symlinks,
        // too); the reader's check of the path is switched off so the refusal
        // names the entry the same way every other op does.
        let config = ZipReadConfig::default()
            .with_allow_path_traversal(true)
            .with_max_file_size(MAX_WRITE as u64)
            .with_max_total_size(MAX_ARCHIVE);
        let zip = crate::zip::ZipFile::from_bytes(&bytes, &config).map_err(|e| match e {
            ZipReadError::FileTooLarge { path, max_size, .. } if max_size == MAX_WRITE as u64 => {
                format!("the archive entry {path:?} is larger than {MAX_WRITE} bytes")
            }
            ZipReadError::FileTooLarge { .. } => {
                format!("the archive unpacks to more than {MAX_ARCHIVE} bytes")
            }
            ZipReadError::TooManyEntries { .. }
            | ZipReadError::UnsafePath(_)
            | ZipReadError::EncryptedFile(_) => format!("the archive is refused: {e}"),
            ZipReadError::InvalidFormat(_)
            | ZipReadError::IoError(_)
            | ZipReadError::FileNotFound(_) => format!("not a zip archive: {e}"),
        })?;

        let prefix = common_project_prefix(&zip.entries);
        let mut disk = NamesOnDisk::default();
        let mut folders: Vec<PathBuf> = Vec::new();
        let mut files: Vec<NewFile<'_>> = Vec::new();
        // The entry that goes to each place, its capital letters aside.
        let mut places: BTreeMap<String, &str> = BTreeMap::new();
        let mut left_out: Vec<String> = Vec::new();
        for entry in &zip.entries {
            let name = entry.path.as_str();
            let rel = prefix
                .as_deref()
                .and_then(|p| name.strip_prefix(p))
                .unwrap_or(name);
            let refused = |e: String| format!("the archive entry {name:?} is refused: {e}");
            let (path, norm, there) = match self.place_of(rel, &mut disk).map_err(refused)? {
                Place::Skipped => {
                    left_out.push(rel.to_string());
                    continue;
                }
                Place::At { norm, .. } if norm.is_empty() => continue,
                Place::At { path, norm, there } => (path, norm, there),
            };
            if there && path.is_dir() != entry.is_directory {
                let (here, new) = if entry.is_directory { ("file", "folder") } else { ("folder", "file") };
                return Err(refused(format!("{norm:?} is a {here} in the project and a {new} in the archive")));
            }
            if entry.is_directory {
                folders.push(path);
                continue;
            }
            if let Some(other) = places.insert(path.to_string_lossy().to_lowercase(), name) {
                return Err(refused(format!("it is the same file as {other:?} on a Mac and on Windows")));
            }
            files.push(NewFile { path, name: norm, bytes: entry.data.as_slice(), replaces: there });
        }

        let there = files.iter().filter(|file| file.replaces).map(|file| file.name.clone()).collect();
        if let Some(question) = replace.question(there) {
            return Ok(Outcome::WouldReplace(question));
        }
        put_all(&root, &folders, &files)?;
        let written: Vec<&str> = files.iter().map(|file| file.name.as_str()).collect();
        Ok(Outcome::Done(json!({ "written": written, "left_out": left_out, "tree": tree(&root) })))
    }
}

/// Where an entry of a zip goes.
enum Place {
    /// `norm`: the path in the project. `there`: something has this name already.
    At { path: PathBuf, norm: String, there: bool },
    /// Into a folder that a zip does not bring ([`is_skipped`]).
    Skipped,
}

/// Whether a zip does not bring `name`: what a project never lists (a `.git` of somebody else can name programs that git starts), and the
/// folder of an import, which has the old files in it. Also in the spellings that a Mac or Windows takes for the same name.
fn is_skipped(name: &str) -> bool {
    // (some disks of a Mac do not see these characters, Windows no dot or space at the end)
    let seen = |c: &char| !matches!(*c, '\u{200c}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{206a}'..='\u{206f}' | '\u{feff}');
    let name: String = name.chars().filter(seen).collect();
    let name = name.trim_end_matches(['.', ' ']).to_lowercase();
    name.starts_with(ASIDE) || SKIP.iter().any(|skip| skip.eq_ignore_ascii_case(&name))
}

/// The names in the folders of the project, each folder read once.
#[derive(Debug, Default)]
struct NamesOnDisk(HashMap<PathBuf, HashMap<String, Vec<String>>>);

impl NamesOnDisk {
    /// What `name` is called in `dir`: the same name, else one that differs only in capital letters.
    fn name_in(&mut self, dir: &Path, name: &str) -> Option<String> {
        let names = self.0.entry(dir.to_path_buf()).or_insert_with(|| {
            let mut names: HashMap<String, Vec<String>> = HashMap::new();
            // (a folder that is not there yet, or cannot be read, has none: the disk answers when a file is put there)
            for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                names.entry(name.to_lowercase()).or_default().push(name);
            }
            names
        });
        let alike = names.get(&name.to_lowercase())?;
        alike.iter().find(|there| *there == name).or_else(|| alike.first()).cloned()
    }
}

// ===========================================================================
// Paths
// ===========================================================================

/// The components of a path relative to a root folder (the project's, the data folder `assert_file` reads under), or why it is not one.
pub(super) fn rel_components(rel: &str) -> Result<Vec<String>, String> {
    match components_below(rel.trim()) {
        Ok(components) => Ok(components.into_iter().map(str::to_string).collect()),
        Err(PathRefusal::Nul) => Err(format!("{rel:?} contains a NUL byte")),
        Err(PathRefusal::Absolute) => Err(format!(
            "{rel:?} is an absolute path; a path is relative to the root folder it is read under"
        )),
        Err(PathRefusal::LeavesTheFolder) => Err(format!(
            "{rel:?} contains '..'; a path may not leave the root folder it is read under"
        )),
        Err(PathRefusal::NoFileOnWindows) => Err(format!(
            "{rel:?} has a name that Windows keeps for a device or for a second content of a file"
        )),
    }
}

/// Where `path` really leads must be inside `root` (canonical), symlinks
/// resolved: the longest existing prefix of `path` is canonicalised and
/// checked (what does not exist yet is created under it), and is the answer.
pub(super) fn ensure_inside(root: &Path, path: &Path, rel: &str) -> Result<PathBuf, String> {
    let mut existing = path.to_path_buf();
    while std::fs::symlink_metadata(&existing).is_err() {
        if !existing.pop() {
            break;
        }
    }
    let real = existing
        .canonicalize()
        .map_err(|e| format!("{rel:?} resolves outside the root folder (cannot resolve: {e})"))?;
    if real.starts_with(root) {
        Ok(real)
    } else {
        Err(format!("{rel:?} resolves outside the root folder"))
    }
}

/// A library or component name that is one plain path segment. On Windows it is also no name of a device: a component
/// called `aux` there is said to be not saved, and the others are saved.
fn is_safe_segment(s: &str) -> bool {
    is_safe_segment_on(s, cfg!(windows))
}

fn is_safe_segment_on(s: &str, on_windows: bool) -> bool {
    let is_plain = !s.is_empty() && s != "." && s != ".." && !s.contains(['/', '\\', '\0', ':']);
    is_plain && (!on_windows || names_a_file_on_windows(s))
}

fn expand_home(p: &str, platform: &PlatformEnv) -> PathBuf {
    if let Some(rest) = p.strip_prefix("~/").or_else(|| (p == "~").then_some("")) {
        if let Some(home) = platform.home_dir() {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(p)
}

fn folder_name(p: &Path) -> String {
    p.file_name().map_or_else(|| "project".to_string(), |n| n.to_string_lossy().into_owned())
}

/// Whether [`write_bytes`] may write over a file that is there.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Over {
    /// The new content takes the place of the old one.
    TheOldFile,
    /// The file must be new. The system says so in the same step that makes it, so a file that another
    /// program made a moment ago is kept.
    NoFile,
}

fn write_bytes(path: &Path, norm: &str, bytes: &[u8], over: Over) -> Result<(), String> {
    if bytes.len() > MAX_WRITE {
        return Err(format!("{norm:?} is larger than {MAX_WRITE} bytes"));
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create the folder for {norm:?}: {e}"))?;
    }
    let written = match over {
        Over::TheOldFile => std::fs::write(path, bytes),
        Over::NoFile => std::fs::File::create_new(path).and_then(|mut file| std::io::Write::write_all(&mut file, bytes)),
    };
    written.map_err(|e| match (over, e.kind()) {
        (Over::NoFile, std::io::ErrorKind::AlreadyExists) => format!("{norm:?} already exists"),
        _ => format!("cannot write {norm:?}: {e}"),
    })
}

fn read_json(path: &Path) -> Result<(Value, Content), String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read: {e}"))?;
    let json = serde_json::from_str(&text).map_err(|e| format!("not JSON: {e}"))?;
    Ok((json, Content::of(text.as_bytes())))
}

fn json_text(v: &Value) -> Result<String, String> {
    serde_json::to_string_pretty(v).map_err(|e| e.to_string())
}

/// Whether everything that is in `file` is also in `now`: a name that `now` does not have must have nothing in it.
fn holds(now: &Value, file: &Value) -> bool {
    match (now, file) {
        (Value::Object(now), Value::Object(file)) => file.iter().all(|(name, there)| match now.get(name) {
            Some(now) => holds(now, there),
            None => match there {
                Value::Null => true,
                Value::String(text) => text.is_empty(),
                Value::Array(list) => list.is_empty(),
                Value::Object(names) => names.is_empty(),
                Value::Bool(_) | Value::Number(_) => false,
            },
        }),
        (Value::Array(now), Value::Array(file)) => now.len() == file.len() && now.iter().zip(file).all(|(now, file)| holds(now, file)),
        _ => now == file,
    }
}

/// The window as files, `(path in the project, what goes in)`: the manifest when there is none yet, the document, the components.
fn files_of_the_window(
    root: &Path,
    builder: &BuilderSession,
    map: &ComponentMap,
    live: Option<&StyledDom>,
    errors: &mut Vec<String>,
) -> Vec<(String, Value)> {
    let mut files = Vec::new();
    if !root.join(MANIFEST).exists() {
        files.push((MANIFEST.to_string(), new_manifest(root)));
    }
    files.push(document_file(builder, live));
    for lib in map.libraries.as_ref().iter().filter(|lib| lib.modifiable) {
        let library = lib.name.as_str();
        for def in lib.components.as_ref() {
            let name = def.id.name.as_str();
            if is_safe_segment(library) && is_safe_segment(name) {
                files.push((component_path(library, name), component_file_json(library, def)));
            } else {
                errors.push(format!("{library}:{name} was not saved: its name cannot be a file name"));
            }
        }
    }
    files
}

/// The document of the window (its stylesheet too) or, before the first edit, what the window shows.
fn document_file(builder: &BuilderSession, live: Option<&StyledDom>) -> (String, Value) {
    (DOCUMENT.to_string(), builder.export_document(live).to_file_json())
}

/// The component of the window with this library and name, as [`files_of_the_window`] has it.
fn component_file(map: &ComponentMap, library: &str, name: &str) -> Option<(String, Value)> {
    let def = component_there(map, library, name)?;
    Some((component_path(library, name), component_file_json(library, def)))
}

fn component_path(library: &str, name: &str) -> String {
    format!("{COMPONENTS}/{library}/{name}.json")
}

/// Whether two paths of the project are one file. Neither has to be there yet.
fn is_one_file(a: &Path, b: &Path) -> bool {
    let no_capitals = cfg!(any(target_vendor = "apple", windows));
    a == b || (no_capitals && a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase())
}

/// The manifest of the project in the folder `root`.
fn new_manifest(root: &Path) -> Value {
    json!({
        "format": MANIFEST_FORMAT,
        "version": 1,
        "name": folder_name(root),
        "created_with": "AzBuilder",
    })
}

fn write_json(path: &Path, v: &Value) -> Result<(), String> {
    let text = json_text(v)?;
    std::fs::write(path, text).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

/// The project as the tree the UI renders: folders first, then files, by
/// name. Symlinks are listed (`kind: "link"`) but never followed.
fn tree(root: &Path) -> Value {
    let mut count = 0;
    json!({
        "name": folder_name(root),
        "path": "",
        "kind": "dir",
        "children": list_dir(root, "", 0, &mut count),
    })
}

fn list_dir(dir: &Path, rel: &str, depth: usize, count: &mut usize) -> Vec<Value> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut entries: Vec<(u8, String, PathBuf, std::fs::Metadata)> = Vec::new();
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if SKIP.contains(&name.as_str()) {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(e.path()) else {
            continue;
        };
        let order = if meta.file_type().is_symlink() {
            1
        } else { u8::from(!meta.is_dir()) };
        entries.push((order, name, e.path(), meta));
    }
    entries.sort_by(|a, b| {
        (a.0, a.1.to_ascii_lowercase(), &a.1).cmp(&(b.0, b.1.to_ascii_lowercase(), &b.1))
    });
    let mut out = Vec::new();
    for (_, name, path, meta) in entries {
        *count += 1;
        if *count > MAX_TREE_ENTRIES {
            break;
        }
        let child_rel = if rel.is_empty() {
            name.clone()
        } else {
            format!("{rel}/{name}")
        };
        if meta.file_type().is_symlink() {
            out.push(json!({ "name": name, "path": child_rel, "kind": "link" }));
        } else if meta.is_dir() {
            let children = if depth < MAX_TREE_DEPTH {
                list_dir(&path, &child_rel, depth + 1, count)
            } else {
                Vec::new()
            };
            out.push(
                json!({ "name": name, "path": child_rel, "kind": "dir", "children": children }),
            );
        } else {
            out.push(
                json!({ "name": name, "path": child_rel, "kind": "file", "size": meta.len() }),
            );
        }
    }
    out
}

/// Every regular file under `dir` (symlinks and SKIP names left out) as
/// `(project-relative path, path)`.
fn collect_files(dir: &Path, rel: &str, depth: usize, out: &mut Vec<(String, PathBuf)>) {
    if depth > MAX_TREE_DEPTH || out.len() > MAX_TREE_ENTRIES {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if SKIP.contains(&name.as_str()) {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(e.path()) else {
            continue;
        };
        let child_rel = if rel.is_empty() {
            name
        } else {
            format!("{rel}/{name}")
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            collect_files(&e.path(), &child_rel, depth + 1, out);
        } else {
            out.push((child_rel, e.path()));
        }
    }
}

/// `Some("X/")` when every entry lives under one folder `X` that holds the
/// manifest (a project zipped together with its folder).
fn common_project_prefix(entries: &[crate::zip::ZipFileEntry]) -> Option<String> {
    let first = entries.first()?.path.replace('\\', "/");
    let top = first.split('/').next()?.to_string();
    if top.is_empty() || top == "." || top == ".." {
        return None;
    }
    let prefix = format!("{top}/");
    let all_under = entries
        .iter()
        .all(|e| e.path.replace('\\', "/").starts_with(&prefix) || e.path == top);
    let has_manifest = entries
        .iter()
        .any(|e| e.path.replace('\\', "/") == format!("{prefix}{MANIFEST}"));
    (all_under && has_manifest).then_some(prefix)
}

/// Standard base64 (padding and whitespace tolerated).
pub(super) fn decode_base64(input: &str) -> Result<Vec<u8>, String> {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut lut = [255u8; 256];
    for (i, &c) in T.iter().enumerate() {
        lut[c as usize] = i as u8;
    }
    let mut out = Vec::with_capacity(input.len() / 4 * 3);
    let (mut acc, mut bits) = (0u32, 0u32);
    for b in input.bytes() {
        if b == b'=' || b.is_ascii_whitespace() {
            continue;
        }
        let v = lut[b as usize];
        if v == 255 {
            return Err("the data is not base64".to_string());
        }
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Ok(out)
}

// ===========================================================================
// File formats
// ===========================================================================

fn is_component_file(norm: &str) -> bool {
    let lower = norm.to_ascii_lowercase();
    lower.starts_with("components/") && lower.ends_with(".json")
}

/// `components/<library>/<name>.json` → `(library, name)`.
fn component_path_names(norm: &str) -> Option<(String, String)> {
    let parts: Vec<&str> = norm.split('/').collect();
    match parts.as_slice() {
        [c, lib, file] if *c == COMPONENTS => {
            let name = file
                .strip_suffix(".json")
                .or_else(|| file.strip_suffix(".JSON"))?;
            Some(((*lib).to_string(), name.to_string()))
        }
        _ => None,
    }
}

/// One component as its project file.
fn component_file_json(library: &str, def: &ComponentDef) -> Value {
    let fields: Vec<Value> = def
        .data_model
        .fields
        .as_ref()
        .iter()
        .map(|f| {
            json!({
                "name": f.name.as_str(),
                "type": super::full::field_type_to_string(&f.field_type),
                "default": super::full::default_value_to_opt_string(&f.default_value),
                "description": f.description.as_str(),
            })
        })
        .collect();
    let mut v = json!({
        "format": COMPONENT_FORMAT,
        "version": 1,
        "library": library,
        "name": def.id.name.as_str(),
        "display_name": def.display_name.as_str(),
        "description": def.description.as_str(),
        "fields": fields,
        "css": def.css.as_str(),
    });
    if let Some(t) = builder::template_of(def) {
        v["template"] = json!(t);
    } else if let Some(source) = def.render_fn_source.as_ref().filter(|_| builder::fits_in_a_file(def)) {
        v["render_fn"] = json!(source.as_str());
    }
    v
}

/// How a component is drawn, as its file says it.
enum Drawn<'a> {
    /// `"template"`: markup, with the fields of the component in it.
    Template(&'a str),
    /// `"render_fn"`: Rust that a person typed. It is kept and never run.
    Rust(&'a str),
    /// The file says nothing about it.
    NotSaid,
}

impl<'a> Drawn<'a> {
    fn of_file(file: &'a serde_json::Map<String, Value>) -> Result<Self, String> {
        let text = |name: &str| match file.get(name) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(text)) => Ok(Some(text.as_str())),
            Some(_) => Err(format!("{name:?} is not a text")),
        };
        match (text("template")?, text("render_fn")?) {
            (Some(_), Some(_)) => Err("it has a \"template\" and a \"render_fn\", and a component is drawn by one of them".to_string()),
            (Some(template), None) => Ok(Self::Template(template)),
            (None, Some(rust)) if rust.trim_start().starts_with(builder::TEMPLATE_MARKER) => {
                Err("its \"render_fn\" is a template; that belongs into \"template\"".to_string())
            }
            (None, Some(rust)) => Ok(Self::Rust(rust)),
            (None, None) => Ok(Self::NotSaid),
        }
    }
}

/// The component a project file describes, and its library. `from_path` is
/// the `(library, name)` its path spells, used when the file leaves them out.
fn read_component(v: &Value, from_path: Option<(String, String)>) -> Result<(String, ComponentDef), String> {
    let obj = v.as_object().ok_or("a component file is a JSON object")?;
    if let Some(f) = obj.get("format").and_then(Value::as_str) {
        if f != COMPONENT_FORMAT {
            return Err(format!("the format is {f:?}, not {COMPONENT_FORMAT:?}"));
        }
    }
    let (path_lib, path_name) = from_path.unwrap_or_default();
    let library = obj
        .get("library")
        .and_then(Value::as_str)
        .map_or(path_lib, str::to_string);
    let name = obj
        .get("name")
        .and_then(Value::as_str)
        .map_or(path_name, str::to_string);
    if library.is_empty() || library == "builtin" || !is_safe_segment(&library) {
        return Err(format!(
            "{library:?} is not a user library (name one in \"library\")"
        ));
    }
    if name.is_empty() || !is_safe_segment(&name) {
        return Err(format!("{name:?} is not a component name"));
    }
    let fields: Vec<super::full::ExportedDataField> = match obj.get("fields") {
        None | Some(Value::Null) => Vec::new(),
        Some(f) => serde_json::from_value(f.clone()).map_err(|e| format!("fields: {e}"))?,
    };
    let fields = super::full::validate_exported_fields(&fields)?;
    let text = |k: &str| obj.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let display = Some(text("display_name"))
        .filter(|d| !d.trim().is_empty())
        .unwrap_or_else(|| name.clone());
    let description = text("description");
    let css = text("css");

    let drawn = Drawn::of_file(obj)?;
    let def = match drawn {
        Drawn::Template(template) => {
            let def = builder::template_component_def(
                &library,
                &name,
                &display,
                &description,
                &css,
                template,
                fields,
            );
            if !template.trim().is_empty() && builder::template_render_tree_json(&def).is_none() {
                return Err("the template does not parse as XML".to_string());
            }
            def
        }
        Drawn::Rust(_) | Drawn::NotSaid => ComponentDef {
            id: ComponentId::new(&library, &name),
            display_name: AzString::from(display.as_str()),
            description: AzString::from(description.as_str()),
            css: AzString::from(css.as_str()),
            source: ComponentSource::UserDefined,
            data_model: ComponentDataModel {
                name: AzString::from(format!("{}Data", type_name(&display)).as_str()),
                description: AzString::from(description.as_str()),
                fields: ComponentDataFieldVec::from_vec(fields),
            },
            render_fn: azul_core::xml::user_defined_render_fn,
            codegen: azul_core::xml::ComponentCodegen::RenderFunction,
            render_fn_source: match drawn {
                Drawn::Rust(source) => Some(AzString::from(source)).into(),
                Drawn::Template(_) | Drawn::NotSaid => None.into(),
            },
        },
    };
    Ok((library, def))
}

/// Register (or replace) the component a project file describes. Answers its library and name.
fn apply_component(map: &mut ComponentMap, v: &Value, from_path: Option<(String, String)>) -> Result<(String, String), String> {
    let (library, def) = read_component(v, from_path)?;
    let name = def.id.name.as_str().to_string();
    upsert_component(map, &library, def)?;
    Ok((library, name))
}

/// The components of the window that have Rust in the place of a template, as `library:name`: a template that comes there replaces it.
fn with_rust(map: &ComponentMap) -> Vec<String> {
    let mut names = Vec::new();
    for lib in map.libraries.as_ref().iter().filter(|lib| lib.modifiable) {
        let has_rust = |def: &&ComponentDef| def.render_fn_source.as_ref().is_some() && builder::template_of(def).is_none();
        names.extend(lib.components.as_ref().iter().filter(has_rust).map(|def| format!("{}:{}", lib.name.as_str(), def.id.name.as_str())));
    }
    names
}

/// The component of the window that has this library and name.
fn component_there<'a>(map: &'a ComponentMap, library: &str, name: &str) -> Option<&'a ComponentDef> {
    let libraries = map.libraries.as_ref().iter().filter(|lib| lib.modifiable && lib.name.as_str() == library);
    libraries.flat_map(|lib| lib.components.as_ref().iter()).find(|there| there.id.name.as_str() == name)
}

/// What goes into the place of `there` when a file brings `new`; `None` when the file says nothing else. A component of the program keeps
/// what no file has, above all its render function, unless the file brings a template to render instead.
fn in_place_of(library: &str, there: &ComponentDef, new: &ComponentDef) -> Option<ComponentDef> {
    let keeps_its_own = builder::template_of(new).is_none() && !builder::fits_in_a_file(there);
    let same_source = keeps_its_own || there.render_fn_source == new.render_fn_source;
    let (here, mut file) = (component_file_json(library, there), component_file_json(library, new));
    if let Some(file) = file.as_object_mut().filter(|_| keeps_its_own) {
        // (Rust in a file does not run, so it takes the place of no function that does)
        file.remove("render_fn");
    }
    if same_source && here == file {
        return None;
    }
    if !keeps_its_own {
        return Some(new.clone());
    }
    Some(ComponentDef {
        display_name: new.display_name.clone(),
        description: new.description.clone(),
        css: new.css.clone(),
        data_model: ComponentDataModel {
            // (a file does not say which of them are required)
            fields: if here["fields"] == file["fields"] { there } else { new }.data_model.fields.clone(),
            ..there.data_model.clone()
        },
        ..there.clone()
    })
}

/// The components of the window that `new` (library and component) would replace with something else, as `library:name`.
pub(super) fn components_replaced<'a>(map: &ComponentMap, new: impl IntoIterator<Item = (&'a str, &'a ComponentDef)>) -> Vec<String> {
    let mut names: Vec<String> = new
        .into_iter()
        .filter(|(library, def)| component_there(map, library, def.id.name.as_str()).is_some_and(|there| in_place_of(library, there, def).is_some()))
        .map(|(_, def)| def.id.qualified_name())
        .collect();
    names.dedup();
    names
}

/// `My Card` → `MyCard`.
fn type_name(display: &str) -> String {
    let s: String = display
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut cs = w.chars();
            cs.next()
                .map_or_default(|f| f.to_ascii_uppercase().to_string() + cs.as_str())
        })
        .collect();
    if s.starts_with(|c: char| c.is_ascii_digit()) || s.is_empty() {
        format!("Component{s}")
    } else {
        s
    }
}

/// Add `def` to `library` (created modifiable + exportable if missing), or
/// put it in the place of the component of the same name ([`in_place_of`]).
pub(super) fn upsert_component(
    map: &mut ComponentMap,
    library: &str,
    def: ComponentDef,
) -> Result<(), String> {
    names::check_library(map, library)?;
    names::check_component(map, library, def.id.name.as_str())?;
    let empty = ComponentLibraryVec::from_const_slice(&[]);
    let mut libs = core::mem::replace(&mut map.libraries, empty).into_library_owned_vec();
    let name = def.id.name.as_str().to_string();
    let result = match libs.iter_mut().find(|l| l.name.as_str() == library) {
        Some(lib) if !lib.modifiable => Err(format!("library '{library}' is not modifiable")),
        Some(lib) => {
            let mut comps =
                core::mem::replace(&mut lib.components, Vec::new().into()).into_library_owned_vec();
            match comps.iter_mut().find(|c| c.id.name.as_str() == name) {
                Some(there) => {
                    if let Some(joined) = in_place_of(library, there, &def) {
                        *there = joined;
                    }
                }
                None => comps.push(def),
            }
            lib.components = ComponentDefVec::from_vec(comps);
            Ok(())
        }
        None => {
            libs.push(ComponentLibrary {
                name: AzString::from(library),
                version: AzString::from_const_str("0.1.0"),
                description: AzString::from_const_str("Loaded from an AzBuilder project"),
                components: ComponentDefVec::from_vec(vec![def]),
                exportable: true,
                modifiable: true,
                data_models: azul_core::xml::ComponentDataModelVec::from_const_slice(&[]),
                enum_models: azul_core::xml::ComponentEnumModelVec::from_const_slice(&[]),
            });
            Ok(())
        }
    };
    map.libraries = ComponentLibraryVec::from_vec(libs);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relative_path_is_split_into_plain_segments() {
        assert_eq!(
            rel_components("styles/app.css").unwrap(),
            ["styles", "app.css"]
        );
        assert_eq!(rel_components("./a//b/").unwrap(), ["a", "b"]);
        assert_eq!(rel_components("a\\b").unwrap(), ["a", "b"]);
        assert!(rel_components("").unwrap().is_empty());
        assert!(rel_components(".").unwrap().is_empty());
    }

    #[test]
    fn a_path_that_could_leave_the_root_is_refused_by_its_spelling() {
        for (p, needle) in [
            ("..", ".."),
            ("a/../../b", ".."),
            ("a\\..\\..\\b", ".."),
            ("/etc/passwd", "absolute"),
            ("\\\\server\\share", "absolute"),
            ("C:\\Windows", "absolute"),
            ("c:/x", "absolute"),
            ("a\0b", "NUL"),
        ] {
            let err = rel_components(p).expect_err(p);
            assert!(err.contains(needle), "{p:?}: expected '{needle}' in {err}");
        }
    }

    #[test]
    fn a_segment_is_safe_only_as_one_plain_name() {
        assert!(is_safe_segment("user") && is_safe_segment("my-card_2"));
        for s in ["", ".", "..", "a/b", "a\\b", "c:", "a\0"] {
            assert!(!is_safe_segment(s), "{s:?}");
        }
    }

    /// A project from a Mac can have a component called `aux`. On Windows one such name must not stop the others from
    /// being saved, so it is sorted out by its name and does not come as far as its path.
    #[test]
    fn a_device_of_windows_is_no_safe_segment_there() {
        for s in ["aux", "con", "NUL", "com1"] {
            assert!(!is_safe_segment_on(s, true), "{s:?}");
            assert!(is_safe_segment_on(s, false), "{s:?}");
        }
        assert!(is_safe_segment_on("auxiliary", true));
    }

    #[test]
    fn a_component_path_names_its_library_and_component() {
        assert_eq!(
            component_path_names("components/user/card.json"),
            Some(("user".to_string(), "card".to_string()))
        );
        assert_eq!(component_path_names("components/card.json"), None);
        assert_eq!(component_path_names("styles/user/card.json"), None);
    }

    #[test]
    fn base64_round_trips() {
        let data: Vec<u8> = (0..=255u8).collect();
        let enc = crate::callbacks::base64_encode(&data);
        assert_eq!(decode_base64(&enc).unwrap(), data);
        assert!(decode_base64("not*base64").is_err());
    }

    #[test]
    fn a_zipped_project_folder_is_unwrapped_only_when_it_holds_the_manifest() {
        let e = |p: &str| crate::zip::ZipFileEntry::file(p, Vec::new());
        assert_eq!(
            common_project_prefix(&[e("proj/azul-project.json"), e("proj/styles/a.css")]),
            Some("proj/".to_string())
        );
        assert_eq!(
            common_project_prefix(&[e("proj/styles/a.css"), e("proj/b.css")]),
            None,
            "no manifest: a folder of the project, keep it"
        );
        assert_eq!(
            common_project_prefix(&[e("proj/azul-project.json"), e("other/x")]),
            None
        );
    }

    #[test]
    fn a_component_file_round_trips_through_the_component_map() {
        let mut map = ComponentMap::default();
        let file = json!({
            "format": "azul-component", "version": 1,
            "library": "lib", "name": "badge", "display_name": "Badge",
            "fields": [ { "name": "text", "type": "String", "default": "New" } ],
            "css": ".badge { color: red; }",
            "template": "<span class=\"badge\">{text}</span>",
        });
        assert_eq!(apply_component(&mut map, &file, None).unwrap(), ("lib".into(), "badge".into()));
        let def = map.get("lib", "badge").expect("registered");
        let back = component_file_json("lib", def);
        assert_eq!(back["template"], "<span class=\"badge\">{text}</span>");
        assert_eq!(back["fields"][0]["name"], "text");
        assert_eq!(back["fields"][0]["default"], "New");
        assert_eq!(back["css"], ".badge { color: red; }");
        // Applying it again replaces, not duplicates.
        apply_component(&mut map, &file, None).unwrap();
        let lib = map
            .libraries
            .as_ref()
            .iter()
            .find(|l| l.name.as_str() == "lib")
            .expect("lib");
        assert_eq!(lib.components.as_ref().len(), 1);
    }

    /// A file that says two things, or something that is no text, is not read as a component without either.
    #[test]
    fn a_component_file_that_does_not_say_how_it_is_drawn_is_refused() {
        let file = |more: Value| {
            let mut file = json!({ "library": "user", "name": "card" });
            for (name, value) in more.as_object().expect("an object") {
                file[name] = value.clone();
            }
            read_component(&file, None).map(|(_, def)| def.render_fn_source.as_ref().map(|source| source.as_str().to_string()))
        };
        assert_eq!(file(json!({ "render_fn": "fn card() {}" })), Ok(Some("fn card() {}".to_string())));
        assert_eq!(file(json!({ "render_fn": null, "template": null })), Ok(None));
        for wrong in [
            json!({ "render_fn": "fn card() {}", "template": "<p/>" }),
            json!({ "render_fn": ["fn card() {}"] }),
            json!({ "template": 7 }),
            json!({ "render_fn": format!("{}\n<p/>", builder::TEMPLATE_MARKER) }),
        ] {
            assert!(file(wrong.clone()).is_err(), "{wrong}");
        }
    }

    #[test]
    fn a_component_file_names_its_library_or_its_path_does() {
        let mut map = ComponentMap::default();
        let bare = json!({ "fields": [], "template": "<div/>" });
        assert_eq!(
            apply_component(&mut map, &bare, Some(("user".into(), "box".into()))).unwrap(),
            ("user".into(), "box".into())
        );
        let err = apply_component(&mut map, &bare, None).expect_err("no library");
        assert!(err.contains("library"), "{err}");
        let builtin = json!({ "library": "builtin", "name": "div" });
        assert!(apply_component(&mut map, &builtin, None).is_err());
    }

    /// `AppConfig::add_component` gives a library that a person can add to; a file has no render function for what is in it.
    #[test]
    fn a_component_of_the_program_keeps_its_render_function_when_a_file_changes_it() {
        fn own(_: &ComponentDef, _: &ComponentDataModel, _: &ComponentMap) -> azul_core::xml::ResultStyledDomRenderDomError {
            unreachable!("nothing is drawn here")
        }
        let read = |css: &str, template: Option<&str>| {
            let file = json!({ "library": "app", "name": "chart", "css": css, "template": template });
            read_component(&file, None).expect("a component").1
        };
        let mut map = ComponentMap::default();
        let mut chart = read("a { color: red; }", None);
        assert!(builder::fits_in_a_file(&chart));
        chart.render_fn = own;
        chart.data_model.name = AzString::from("ChartProps");
        upsert_component(&mut map, "app", chart).expect("nothing is there yet");
        let there = |map: &ComponentMap| component_there(map, "app", "chart").expect("it is there").clone();
        let is_own = |map: &ComponentMap| there(map).render_fn as *const () as usize == own as *const () as usize;
        let asked = |map: &ComponentMap, new: &ComponentDef| components_replaced(map, [("app", new)]);

        let same = read("a { color: red; }", None);
        assert!(asked(&map, &same).is_empty(), "the file says the same");
        upsert_component(&mut map, "app", same).expect("nothing to do");
        assert!(is_own(&map));

        let other = read("a { color: blue; }", None);
        assert_eq!(asked(&map, &other), ["app:chart"]);
        upsert_component(&mut map, "app", other).expect("joined");
        assert_eq!(there(&map).css.as_str(), "a { color: blue; }", "what a person wrote into the file is not lost at the next save");
        assert!(is_own(&map) && there(&map).data_model.name.as_str() == "ChartProps");

        let rust = json!({ "library": "app", "name": "chart", "css": "a { color: blue; }", "render_fn": "fn chart() {}" });
        let rust = read_component(&rust, None).expect("a component").1;
        assert!(asked(&map, &rust).is_empty(), "Rust in a file does not run, so the function of the program stays");
        upsert_component(&mut map, "app", rust).expect("nothing to do");
        assert!(is_own(&map));

        // What is typed over the function of the program is in no file, and a person hears that.
        let mut typed = there(&map);
        typed.render_fn_source = Some(AzString::from("fn chart() { /* mine */ }")).into();
        assert!(component_file_json("app", &typed).get("render_fn").is_none());
        let mut with_typed = ComponentMap::default();
        upsert_component(&mut with_typed, "app", typed).expect("nothing is there yet");
        let mut project = ProjectSession::default();
        let builder = BuilderSession::default();
        assert!(project.not_saved(&builder, &with_typed).is_empty(), "the program brings it back");
        project.typed_render_fn("app", "chart", "fn chart() { /* mine */ }");
        assert_eq!(project.rust_not_saved(&with_typed), ["app:chart"]);
        assert_eq!(project.not_saved(&builder, &with_typed), ["app:chart"]);

        let drawn = read("a { color: blue; }", Some("<p>mine</p>"));
        assert_eq!(asked(&map, &drawn), ["app:chart"]);
        upsert_component(&mut map, "app", drawn).expect("replaced");
        assert!(builder::fits_in_a_file(&there(&map)) && builder::template_of(&there(&map)).is_some());
    }

    #[test]
    fn a_file_is_known_only_when_the_window_has_all_that_is_in_it() {
        let now = json!({ "name": "card", "css": "a", "fields": [{ "name": "text", "description": "" }], "version": 1 });
        for file in [
            now.clone(),
            json!({ "name": "card", "note": "", "more": null }),
            json!({ "fields": [{ "name": "text" }], "template": "" }),
        ] {
            assert!(holds(&now, &file), "{file}");
        }
        for file in [
            json!({ "name": "card", "note": "mine" }),
            json!({ "css": "b" }),
            json!({ "fields": [] }),
            json!({ "fields": [{ "name": "text" }, { "name": "other" }] }),
            json!({ "name": "card", "locked": false }),
            json!([]),
        ] {
            assert!(!holds(&now, &file), "{file}");
        }
    }

    #[test]
    fn the_names_a_zip_does_not_bring_are_known_in_every_spelling() {
        for name in [".git", ".GIT", ".git.", ".git ", ".g\u{200c}it", ".azul-import-0", ".Azul-Import-7", "target", ".DS_Store"] {
            assert!(is_skipped(name), "{name:?}");
        }
        for name in [".gitignore", ".github", "git", "targets", "styles", "a.b"] {
            assert!(!is_skipped(name), "{name:?}");
        }
    }
}

#[cfg(test)]
#[path = "project_files_test.rs"]
mod project_files_test;
