//! Deep apt inspection: what the packages a job installs really contain.
//!
//! A job that runs `apt-get install P` does not need the package. It needs what the package gives
//! the job. This module reads the package index and the contents index of the job's image (Ubuntu
//! 22.04 or 24.04), finds the dependency closure of each package, classes each package by its
//! files (program, shared library, static library, header, data) and maps the programs it ships to
//! the tools of the store. For a program the store does not have, it names the Debian source
//! package. It measures; nothing is installed. `docs/ci-mesh-language-caches.md` section 9 has the
//! design.
//!
//! The indexes are downloaded with `curl` (the Ubuntu mirrors take no hybrid key exchange group, so
//! the strict client of the program refuses to connect to them): https only for the address and for each
//! redirect, no `.curlrc`, a time limit and a size limit, and read through the gzip decoder of the
//! program, as the digests of the `Release` file say, and kept by digest in a folder next to the
//! tool cache. `apt_library` reads each index once for a call and keeps the parsed form of it.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs,
    io::{self, BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde_json::{json, Value};

use crate::{
    apt::{Class, Table},
    catalogue::Catalogue,
    check::{self, Verdict},
};

/// More packages than this in an index are not read.
const MOST_PACKAGES: usize = 500_000;
/// More paths of one package than this are not kept.
const MOST_PATHS: usize = 100_000;
/// The closure of one package is cut here.
const MOST_CLOSURE: usize = 5_000;
/// A metapackage is followed this deep.
const DEEPEST_META: usize = 3;
/// The programs of a package named in a line.

/// An image of GitHub Actions, the Ubuntu release it is made from and the architecture of its packages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Image {
    pub name: &'static str,
    pub codename: &'static str,
    /// The name of the architecture in the archive: `amd64` or `arm64`.
    pub arch: &'static str,
}

impl Image {
    /// The mirror that has the packages of this architecture.
    pub fn mirror(&self) -> &'static str {
        if self.arch == "arm64" {
            MIRROR_ARM64
        } else {
            MIRROR
        }
    }
}

pub static IMAGES: [Image; 4] = [
    Image { name: "ubuntu-22.04", codename: "jammy", arch: "amd64" },
    Image { name: "ubuntu-24.04", codename: "noble", arch: "amd64" },
    Image { name: "ubuntu-22.04-arm", codename: "jammy", arch: "arm64" },
    Image { name: "ubuntu-24.04-arm", codename: "noble", arch: "arm64" },
];

/// Where the indexes of amd64 come from.
pub static MIRROR: &str = "https://archive.ubuntu.com/ubuntu";
/// Where the indexes of arm64 come from: the archive of amd64 does not have them.
pub static MIRROR_ARM64: &str = "https://ports.ubuntu.com/ubuntu-ports";
/// The pockets of a release that the image takes packages from, in the order later ones win.
static POCKETS: [&str; 2] = ["", "-updates"];
static AREAS: [&str; 2] = ["main", "universe"];

pub fn image_of(label: &str) -> Option<Image> {
    let label = if label == "ubuntu-latest" { "ubuntu-24.04" } else { label };
    IMAGES.iter().copied().find(|i| i.name == label)
}

// ---------------------------------------------------------------------------------------
// the package index

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PackageInfo {
    pub name: String,
    pub version: String,
    /// The Debian source package it is built from.
    pub source: String,
    pub section: String,
    /// `Pre-Depends` and `Depends`: groups of alternatives.
    pub depends: Vec<Vec<String>>,
    pub recommends: Vec<Vec<String>>,
    pub provides: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Index {
    pub packages: BTreeMap<String, PackageInfo>,
    /// A virtual name, and the packages that provide it.
    pub provides: BTreeMap<String, Vec<String>>,
}

/// `a (>= 1.2) | b:any, c [amd64]` is `[[a, b], [c]]`.
pub fn relations(text: &str) -> Vec<Vec<String>> {
    text.split(',')
        .map(|group| {
            group
                .split('|')
                .filter_map(|alternative| {
                    let name: String = alternative
                        .trim()
                        .chars()
                        .take_while(|c| !matches!(c, ' ' | '(' | ':' | '[' | '<' | '\t'))
                        .collect();
                    (!name.is_empty()).then_some(name)
                })
                .collect::<Vec<String>>()
        })
        .filter(|group| !group.is_empty())
        .collect()
}

/// Every line of `reader` to `on`, with the line break taken off. A byte outside UTF-8 is replaced, and an error of the reader (a gzip
/// stream that is cut, a limit of time) ends the reading as an error.
pub fn each_line(mut reader: impl BufRead, mut on: impl FnMut(&str)) -> io::Result<()> {
    let mut raw = Vec::new();
    loop {
        raw.clear();
        if reader.read_until(b'\n', &mut raw)? == 0 {
            return Ok(());
        }
        if raw.last() == Some(&b'\n') {
            raw.pop();
            if raw.last() == Some(&b'\r') {
                raw.pop();
            }
        }
        on(&String::from_utf8_lossy(&raw));
    }
}

impl Index {
    /// Adds the packages of a `Packages` file. A package that is in the index already is replaced:
    /// read the release before its updates. An error of the reader is the answer.
    pub fn try_read(&mut self, reader: impl BufRead) -> io::Result<()> {
        let mut stanza: BTreeMap<String, String> = BTreeMap::new();
        each_line(reader, |line| {
            if line.is_empty() {
                self.add(&mut stanza);
                return;
            }
            if line.starts_with(' ') || line.starts_with('\t') {
                return;
            }
            if let Some((key, value)) = line.split_once(':') {
                if matches!(
                    key,
                    "Package" | "Version" | "Source" | "Section" | "Depends" | "Pre-Depends" | "Recommends" | "Provides"
                ) {
                    stanza.insert(key.to_string(), value.trim().to_string());
                }
            }
        })?;
        self.add(&mut stanza);
        Ok(())
    }

    /// [`Index::try_read`] of a text that is in memory.
    #[cfg(test)]
    pub fn read(&mut self, reader: impl BufRead) {
        self.try_read(reader).expect("a text in memory is read whole");
    }

    fn add(&mut self, stanza: &mut BTreeMap<String, String>) {
        let fields = std::mem::take(stanza);
        let Some(name) = fields.get("Package").cloned() else { return };
        if self.packages.len() >= MOST_PACKAGES {
            return;
        }
        let source = fields
            .get("Source")
            .map(|s| s.split(' ').next().unwrap_or("").to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| name.clone());
        let mut depends = fields.get("Pre-Depends").map(|t| relations(t)).unwrap_or_default();
        depends.extend(fields.get("Depends").map(|t| relations(t)).unwrap_or_default());
        let provides: Vec<String> = fields
            .get("Provides")
            .map(|t| relations(t).into_iter().flatten().collect())
            .unwrap_or_default();
        for virtual_name in &provides {
            let providers = self.provides.entry(virtual_name.clone()).or_default();
            if !providers.contains(&name) {
                providers.push(name.clone());
            }
        }
        self.packages.insert(
            name.clone(),
            PackageInfo {
                name,
                version: fields.get("Version").cloned().unwrap_or_default(),
                source,
                section: fields.get("Section").cloned().unwrap_or_default(),
                depends,
                recommends: fields.get("Recommends").map(|t| relations(t)).unwrap_or_default(),
                provides,
            },
        );
    }

    #[cfg(test)]
    pub fn get(&self, name: &str) -> Option<&PackageInfo> {
        self.packages.get(name)
    }

    /// The package of that name, or the first that provides the name.
    pub fn resolve(&self, name: &str) -> Option<&PackageInfo> {
        self.packages.get(name).or_else(|| {
            self.provides
                .get(name)
                .and_then(|list| list.iter().find_map(|p| self.packages.get(p)))
        })
    }

    /// The packages `apt-get install roots` installs besides what is there: the roots, what they
    /// depend on, and what they recommend unless `--no-install-recommends`. The first alternative
    /// of a group that the index knows is the one apt takes.
    pub fn closure(&self, roots: &[String], recommends: bool) -> Closure {
        let mut out = Closure::default();
        let mut queue: VecDeque<String> = VecDeque::new();
        for root in roots {
            match self.resolve(root) {
                Some(info) => queue.push_back(info.name.clone()),
                None => {
                    out.missing.insert(root.clone());
                }
            }
        }
        while let Some(name) = queue.pop_front() {
            if !out.packages.insert(name.clone()) {
                continue;
            }
            if out.packages.len() >= MOST_CLOSURE {
                out.cut = true;
                break;
            }
            let Some(info) = self.packages.get(&name) else { continue };
            let groups = info.depends.iter().chain(info.recommends.iter().take(if recommends { usize::MAX } else { 0 }));
            for group in groups {
                match group.iter().find_map(|alternative| self.resolve(alternative)) {
                    Some(found) => queue.push_back(found.name.clone()),
                    None => {
                        if let Some(first) = group.first() {
                            out.missing.insert(first.clone());
                        }
                    }
                }
            }
        }
        out
    }
}

#[derive(Clone, Debug, Default)]
pub struct Closure {
    pub packages: BTreeSet<String>,
    /// Names the index does not know.
    pub missing: BTreeSet<String>,
    /// The closure was cut at the limit.
    pub cut: bool,
}

// ---------------------------------------------------------------------------------------
// the contents index

/// The path and the packages of one line of `Contents-<arch>`:
/// `usr/bin/curl                web/curl`.
fn contents_line(line: &str) -> Option<(&str, Vec<&str>)> {
    let (path, who) = line.rsplit_once([' ', '\t'])?;
    let path = path.trim_end();
    if path.is_empty() {
        return None;
    }
    let packages: Vec<&str> = who.split(',').filter_map(|p| p.rsplit('/').next()).filter(|p| !p.is_empty()).collect();
    (!packages.is_empty()).then_some((path, packages))
}

/// The files of the packages in `wanted`, from a `Contents` file.
#[cfg(test)]
pub fn read_contents(reader: impl BufRead, wanted: &BTreeSet<String>) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for line in reader.lines().map_while(Result::ok) {
        let Some((path, packages)) = contents_line(&line) else { continue };
        for package in packages {
            if wanted.contains(package) {
                let files = out.entry(package.to_string()).or_default();
                if files.len() < MOST_PATHS {
                    files.push(path.to_string());
                }
            }
        }
    }
    out
}

/// What the files of every package of a `Contents` file are: each path is classed on the way and only the counts and the names of
/// the programs are kept, so that one read answers for every package and the answer is small.
pub fn read_contents_summary(reader: impl BufRead) -> io::Result<BTreeMap<String, Files>> {
    let mut out: BTreeMap<String, (Files, usize)> = BTreeMap::new();
    each_line(reader, |line| {
        let Some((path, packages)) = contents_line(line) else { return };
        let class = file_class(path);
        for package in packages {
            if !out.contains_key(package) {
                out.insert(package.to_string(), (Files::default(), 0));
            }
            if let Some((files, seen)) = out.get_mut(package) {
                if *seen < MOST_PATHS {
                    files.add_class(class, path);
                    *seen += 1;
                }
            }
        }
    })?;
    Ok(out
        .into_iter()
        .map(|(package, (mut files, _))| {
            files.finish();
            (package, files)
        })
        .collect())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileClass {
    Program,
    SharedLibrary,
    StaticLibrary,
    /// `libfoo.so`: what a linker opens by `-lfoo`.
    LinkLibrary,
    Header,
    Data,
    /// Manuals, changelogs, translations: not needed by a job.
    Docs,
    Other,
}

fn in_library_folder(path: &str) -> bool {
    let parts: Vec<&str> = path.split('/').collect();
    matches!(parts.first(), Some(&"usr") | Some(&"lib")) && parts.len() <= 5 && parts.iter().any(|p| *p == "lib" || p.ends_with("-linux-gnu"))
}

/// One path of a package, by where it is and what it is called.
pub fn file_class(path: &str) -> FileClass {
    let name = path.rsplit('/').next().unwrap_or(path);
    for folder in ["usr/bin/", "bin/", "usr/sbin/", "sbin/", "usr/games/"] {
        if path.starts_with(folder) {
            return FileClass::Program;
        }
    }
    if path.starts_with("usr/include/") {
        return FileClass::Header;
    }
    for folder in ["usr/share/doc/", "usr/share/man/", "usr/share/info/", "usr/share/locale/", "usr/share/lintian/", "usr/share/bash-completion/", "usr/share/menu/", "usr/share/pixmaps/"] {
        if path.starts_with(folder) {
            return FileClass::Docs;
        }
    }
    if name.ends_with(".a") && path.contains("lib") {
        return FileClass::StaticLibrary;
    }
    if name.ends_with(".so") && name.starts_with("lib") && in_library_folder(path) {
        return FileClass::LinkLibrary;
    }
    if name.ends_with(".so") || name.contains(".so.") {
        return FileClass::SharedLibrary;
    }
    if path.starts_with("usr/share/") || path.starts_with("etc/") {
        return FileClass::Data;
    }
    FileClass::Other
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Files {
    /// The names of the programs.
    pub programs: Vec<String>,
    pub shared: usize,
    pub static_libs: usize,
    pub link_libs: usize,
    pub headers: usize,
    pub data: usize,
    pub docs: usize,
    pub other: usize,
}

impl Files {
    #[cfg(test)]
    pub fn of(paths: &[String]) -> Files {
        let mut out = Files::default();
        for path in paths {
            out.add_class(file_class(path), path);
        }
        out.finish();
        out
    }

    /// Counts one path of the class `class`.
    pub fn add_class(&mut self, class: FileClass, path: &str) {
        match class {
            FileClass::Program => self.programs.push(path.rsplit('/').next().unwrap_or(path).to_string()),
            FileClass::SharedLibrary => self.shared += 1,
            FileClass::StaticLibrary => self.static_libs += 1,
            FileClass::LinkLibrary => self.link_libs += 1,
            FileClass::Header => self.headers += 1,
            FileClass::Data => self.data += 1,
            FileClass::Docs => self.docs += 1,
            FileClass::Other => self.other += 1,
        }
    }

    /// The names of the programs, sorted and once each: call it when the last path is counted.
    pub fn finish(&mut self) {
        self.programs.sort();
        self.programs.dedup();
    }

    pub fn total(&self) -> usize {
        self.programs.len() + self.shared + self.static_libs + self.link_libs + self.headers + self.data + self.docs + self.other
    }
}

/// What a package is, by its files.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Role {
    /// Only data (fonts, certificates, schemas) and documents.
    Data,
    /// Programs that every tool of the store covers.
    Store,
    /// Headers and libraries to link against, no programs: a sysroot of data for a linker. Whether
    /// the job only links is told by the trace of a run.
    LinkOnly,
    /// Shared libraries for a program that runs.
    Library,
    /// Some of its programs have a tool in the store, some do not.
    Partial,
    /// Programs the store has no tool for.
    Native,
    /// No files of its own: it depends on others.
    Meta,
    /// The index does not know it.
    Unknown,
}

impl Role {
    pub fn name(self) -> &'static str {
        match self {
            Role::Data => "data",
            Role::Store => "store tools",
            Role::LinkOnly => "link-only candidate",
            Role::Library => "run-time library",
            Role::Partial => "some programs missing",
            Role::Native => "native programs",
            Role::Meta => "metapackage",
            Role::Unknown => "unknown",
        }
    }
}

/// One package, looked at.
#[derive(Clone, Debug)]
pub struct Looked {
    pub name: String,
    pub role: Role,
    pub source: String,
    pub version: String,
    pub files: Files,
    /// The class of the hand table, which stays the fallback.
    pub table: Class,
    /// Programs the store has no tool for.
    pub missing: Vec<String>,
    pub in_store: usize,
    /// What a metapackage stands for.
    pub leaves: Vec<String>,
    pub closure: usize,
}

/// The index, the files of every package, and the answer of the store.
pub struct Deep<'a> {
    pub index: &'a Index,
    pub files: &'a BTreeMap<String, Files>,
    pub catalogue: &'a Catalogue,
    pub table: &'a Table,
    pub recommends: bool,
}

impl Deep<'_> {
    fn role_of(&self, name: &str) -> (Role, Files, Vec<String>, usize) {
        let Some(info) = self.index.resolve(name) else {
            return (Role::Unknown, Files::default(), Vec::new(), 0);
        };
        let files = self.files.get(&info.name).cloned().unwrap_or_default();
        if !files.programs.is_empty() {
            let mut missing = Vec::new();
            let mut in_store = 0;
            for program in &files.programs {
                match check::program_check(self.catalogue, program).0 {
                    Verdict::Ok | Verdict::Patched => in_store += 1,
                    _ => missing.push(program.clone()),
                }
            }
            let role = if missing.is_empty() {
                Role::Store
            } else if in_store == 0 {
                Role::Native
            } else {
                Role::Partial
            };
            return (role, files, missing, in_store);
        }
        let role = if files.headers + files.static_libs + files.link_libs > 0 {
            Role::LinkOnly
        } else if files.shared > 0 {
            Role::Library
        } else if files.data + files.docs > 0 && files.other == 0 {
            Role::Data
        } else if files.total() == 0 {
            Role::Meta
        } else {
            Role::Library
        };
        (role, files, Vec::new(), 0)
    }

    pub fn look(&self, name: &str) -> Looked {
        let (role, files, missing, in_store) = self.role_of(name);
        let info = self.index.resolve(name);
        let mut leaves = Vec::new();
        if role == Role::Meta {
            self.leaves_of(name, 0, &mut leaves);
        }
        let closure = self.index.closure(&[name.to_string()], self.recommends).packages.len();
        Looked {
            name: name.to_string(),
            role,
            source: info.map(|i| i.source.clone()).unwrap_or_default(),
            version: info.map(|i| i.version.clone()).unwrap_or_default(),
            files,
            table: self.table.lookup(name).0,
            missing,
            in_store,
            leaves,
            closure,
        }
    }

    /// The packages a metapackage stands for: its dependencies that have files of their own.
    fn leaves_of(&self, name: &str, depth: usize, out: &mut Vec<String>) {
        let Some(info) = self.index.resolve(name) else { return };
        for group in &info.depends {
            let Some(found) = group.iter().find_map(|a| self.index.resolve(a)) else { continue };
            let (role, _, _, _) = self.role_of(&found.name);
            if role == Role::Meta && depth < DEEPEST_META {
                self.leaves_of(&found.name, depth + 1, out);
            } else if !out.contains(&found.name) && out.len() < MOST_CLOSURE {
                out.push(found.name.clone());
            }
        }
    }
}

// ---------------------------------------------------------------------------------------
// jobs

/// How a job stands, from the packages it names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Standing {
    /// Data and store tools only.
    StoreOnly,
    /// Also headers and libraries to link against.
    WithLinkOnly,
    /// A package the index does not know, or a list made up when the job runs.
    Unknown,
    /// Native programs or libraries that a program loads. The worst: it is never hidden.
    Native,
}

impl Standing {
    pub fn name(self) -> &'static str {
        match self {
            Standing::StoreOnly => "data and store tools only",
            Standing::WithLinkOnly => "store, data and link-only candidates",
            Standing::Native => "native programs or run-time libraries",
            Standing::Unknown => "a package the index does not know",
        }
    }
}

#[derive(Clone, Debug)]
pub struct DeepJob {
    pub job: String,
    /// What each named package is (a metapackage by what it stands for).
    pub packages: Vec<(String, Role)>,
    pub standing: Standing,
    /// The source packages of its native programs.
    pub sources: BTreeSet<String>,
    pub dynamic: usize,
}

#[derive(Clone, Debug, Default)]
pub struct DeepSummary {
    pub image: String,
    pub index: String,
    pub recommends: bool,
    pub packages: Vec<Looked>,
    pub jobs: Vec<DeepJob>,
    /// `(source, jobs it touches, jobs it unblocks alone)`, most first.
    pub sources: Vec<(String, usize, usize)>,
}

impl DeepSummary {
    pub fn of(deep: &Deep, uses: &[crate::apt::PackageUse], image: &str, index: &str) -> DeepSummary {
        let mut named: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        let mut dynamic: BTreeMap<&str, usize> = BTreeMap::new();
        for item in uses {
            let entry = named.entry(item.job.as_str()).or_default();
            if item.dynamic {
                *dynamic.entry(item.job.as_str()).or_default() += 1;
            } else {
                entry.insert(item.package.as_str());
            }
        }
        let mut looked: BTreeMap<String, Looked> = BTreeMap::new();
        let mut jobs = Vec::new();
        for (job, names) in &named {
            let mut packages = Vec::new();
            let mut sources = BTreeSet::new();
            let mut standing = Standing::StoreOnly;
            for name in names {
                let item = looked.entry((*name).to_string()).or_insert_with(|| deep.look(name)).clone();
                let leaves: Vec<Looked> = if item.role == Role::Meta && !item.leaves.is_empty() {
                    item.leaves
                        .iter()
                        .map(|leaf| looked.entry(leaf.clone()).or_insert_with(|| deep.look(leaf)).clone())
                        .collect()
                } else {
                    vec![item.clone()]
                };
                for leaf in leaves {
                    standing = standing.max(match leaf.role {
                        Role::Data | Role::Store | Role::Meta => Standing::StoreOnly,
                        Role::LinkOnly => Standing::WithLinkOnly,
                        Role::Library | Role::Partial | Role::Native => Standing::Native,
                        Role::Unknown => Standing::Unknown,
                    });
                    if matches!(leaf.role, Role::Partial | Role::Native) && !leaf.source.is_empty() {
                        sources.insert(leaf.source.clone());
                    }
                    packages.push((leaf.name.clone(), leaf.role));
                }
            }
            // an unknown package does not hide a native one
            let dynamic_count = dynamic.get(job).copied().unwrap_or(0);
            if dynamic_count > 0 && standing < Standing::Unknown {
                standing = Standing::Unknown;
            }
            packages.sort();
            packages.dedup();
            jobs.push(DeepJob {
                job: (*job).to_string(),
                packages,
                standing,
                sources,
                dynamic: dynamic_count,
            });
        }
        // the source packages that would unblock the most jobs
        let mut all: BTreeSet<&String> = BTreeSet::new();
        for job in &jobs {
            all.extend(job.sources.iter());
        }
        let mut sources: Vec<(String, usize, usize)> = all
            .into_iter()
            .map(|source| {
                let touched = jobs.iter().filter(|j| j.sources.contains(source)).count();
                let alone = jobs
                    .iter()
                    .filter(|j| j.sources.len() == 1 && j.sources.contains(source) && j.standing == Standing::Native)
                    .count();
                (source.clone(), touched, alone)
            })
            .collect();
        sources.sort_by(|a, b| b.1.cmp(&a.1).then(b.2.cmp(&a.2)).then(a.0.cmp(&b.0)));
        let mut packages: Vec<Looked> = looked.into_values().collect();
        packages.sort_by(|a, b| a.name.cmp(&b.name));
        DeepSummary { image: image.to_string(), index: index.to_string(), recommends: deep.recommends, packages, jobs, sources }
    }

    pub fn in_standing(&self, standing: Standing) -> usize {
        self.jobs.iter().filter(|j| j.standing == standing).count()
    }

    pub fn json(&self) -> Value {
        json!({
            "image": self.image,
            "index": self.index,
            "recommends": self.recommends,
            "packages": self.packages.iter().map(|p| json!({
                "package": p.name, "role": p.role.name(), "source": p.source, "version": p.version,
                "hand_table": p.table.name(),
                "programs": p.files.programs.len(), "shared": p.files.shared, "static": p.files.static_libs,
                "link": p.files.link_libs, "headers": p.files.headers, "data": p.files.data, "docs": p.files.docs,
                "missing_programs": p.missing, "programs_in_store": p.in_store, "closure": p.closure, "leaves": p.leaves,
            })).collect::<Vec<_>>(),
            "jobs": self.jobs.iter().map(|j| json!({
                "job": j.job, "standing": j.standing.name(),
                "packages": j.packages.iter().map(|(n, r)| json!({"package": n, "role": r.name()})).collect::<Vec<_>>(),
                "sources": j.sources, "dynamic": j.dynamic,
            })).collect::<Vec<_>>(),
            "totals": {
                "jobs": self.jobs.len(),
                "store_only": self.in_standing(Standing::StoreOnly),
                "with_link_only": self.in_standing(Standing::WithLinkOnly),
                "native": self.in_standing(Standing::Native),
                "unknown": self.in_standing(Standing::Unknown),
            },
            "sources": self.sources.iter().map(|(s, t, a)| json!({"source": s, "jobs": t, "alone": a})).collect::<Vec<_>>(),
        })
    }
}

// ---------------------------------------------------------------------------------------
// the indexes of a mirror

/// What `Release` says about the files of one release: path, SHA-256.
pub fn release_digests(text: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut in_sha256 = false;
    for line in text.lines() {
        if !line.starts_with(' ') {
            in_sha256 = line.starts_with("SHA256:");
            continue;
        }
        if !in_sha256 {
            continue;
        }
        let words: Vec<&str> = line.split_whitespace().collect();
        if let [digest, _size, path] = words.as_slice() {
            if digest.len() == 64 {
                out.insert((*path).to_string(), (*digest).to_string());
            }
        }
    }
    out
}

/// A file of a mirror is at most this long: the biggest index of Ubuntu (the contents of one pocket) is below 100 MiB.
const MOST_INDEX_BYTES: u64 = 256 << 20;
/// A download takes at most this long.
const MOST_DOWNLOAD_SECONDS: u64 = 900;

/// A download that fails halfway starts again from its first byte, at most this many times in all.
const DOWNLOAD_TRIES: u64 = 3;
/// The exit code of curl when a transfer passes its time.
const CURL_TIMED_OUT: i32 = 28;
/// The words of the line of a download that passed its time: the library of the call reads them as the limit of the apt step.
pub const DOWNLOAD_TOO_LONG: &str = "the download took longer than";

/// The arguments of the program that downloads `url` in at most `seconds` seconds (cut to `MOST_DOWNLOAD_SECONDS` at most): no
/// `.curlrc` (`-q` comes first), only https for the address and for every redirect, a time and a size limit, and the body on the
/// standard output.
fn download_arguments(url: &str, seconds: u64) -> Vec<String> {
    let seconds = seconds.min(MOST_DOWNLOAD_SECONDS).to_string();
    let mut arguments: Vec<String> = ["-q", "-fsSL", "--proto", "=https", "--proto-redir", "=https", "--max-time"].map(str::to_string).to_vec();
    arguments.push(seconds);
    arguments.extend(["--max-filesize".to_string(), MOST_INDEX_BYTES.to_string(), "-o".to_string(), "-".to_string(), url.to_string()]);
    arguments
}

/// Downloads `url` into `to` in at most `seconds` seconds. An address is https or a `file://` folder (a mirror of a test). The body is
/// written to a `.part` file next to `to`, at most `most` bytes of it: a longer body ends the download and the `.part` file is removed.
fn download(url: &str, to: &Path, seconds: u64) -> Result<(), String> {
    download_with("curl", url, to, MOST_INDEX_BYTES, seconds)
}

/// [`download`] with the program that fetches an https address and the longest body named. The `.part` file is named by the process, so
/// that two processes that fetch one index at once write two files. A transfer that fails starts again from its first byte in a new
/// `.part` file (curl with `--retry` and `-o -` writes the bytes of a failed try and then the whole body to the same stream).
pub(crate) fn download_with(program: &str, url: &str, to: &Path, most: u64, seconds: u64) -> Result<(), String> {
    let name = to.file_name().map_or_else(|| "download".to_string(), |n| n.to_string_lossy().into_owned());
    let partial = to.with_file_name(format!("{name}.{}.part", std::process::id()));
    let failed = |e: std::io::Error| format!("{}: {e}", partial.display());
    if let Some(path) = url.strip_prefix("file://") {
        // the part is a new file with mode 0600, whatever the mode of the file it copies
        let mut from = fs::File::open(path).map_err(|e| format!("{url}: {e}"))?;
        let _ = fs::remove_file(&partial);
        let mut file = crate::private::create(&partial).map_err(failed)?;
        let copied = std::io::copy(&mut (&mut from).take(most + 1), &mut file).map_err(failed);
        drop(file);
        if copied.as_ref().map_or(true, |bytes| *bytes > most) {
            let _ = fs::remove_file(&partial);
            return Err(copied.err().unwrap_or_else(|| format!("{url}: the answer is longer than {most} bytes and was cut")));
        }
    } else if url.starts_with("https://") {
        let began = Instant::now();
        for attempt in 1..=DOWNLOAD_TRIES {
            let left = seconds.saturating_sub(began.elapsed().as_secs()).max(1);
            match download_once(program, url, &partial, most, left, seconds) {
                Ok(()) => break,
                Err((why, again)) => {
                    if !again || attempt == DOWNLOAD_TRIES || began.elapsed().as_secs() >= seconds {
                        return Err(why);
                    }
                    thread::sleep(Duration::from_millis(500 * attempt));
                }
            }
        }
    } else {
        return Err(format!("{url}: only https:// and file:// addresses are downloaded"));
    }
    fs::rename(&partial, to).map_err(|e| format!("{}: {e}", to.display()))
}

/// One try of an https download into `partial`. The error says whether another try can help: a body that is too long, a transfer that
/// passed its time and a program that fails to start are final.
fn download_once(program: &str, url: &str, partial: &Path, most: u64, left: u64, seconds: u64) -> Result<(), (String, bool)> {
    let failed = |e: std::io::Error| (format!("{}: {e}", partial.display()), false);
    let mut file = crate::private::create(partial).map_err(failed)?;
    let spawned = Command::new(program).args(download_arguments(url, left)).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    let mut child = spawned.map_err(|e| {
        let _ = fs::remove_file(partial);
        (format!("{program}: {e}"), false)
    })?;
    let mut body = child.stdout.take().ok_or_else(|| (format!("{program}: no output"), false))?;
    let copied = std::io::copy(&mut (&mut body).take(most + 1), &mut file).map_err(failed);
    let too_long = copied.as_ref().is_ok_and(|bytes| *bytes > most);
    if too_long || copied.is_err() {
        let _ = child.kill();
    }
    drop(body);
    let status = child.wait().map_err(|e| (format!("{program}: {e}"), false));
    let mut said = String::new();
    if let Some(mut errors) = child.stderr.take() {
        let _ = errors.take(4096).read_to_string(&mut said);
    }
    drop(file);
    if too_long {
        let _ = fs::remove_file(partial);
        return Err((format!("{url}: the answer is longer than {most} bytes and was cut"), false));
    }
    if let Err(e) = copied {
        let _ = fs::remove_file(partial);
        return Err(e);
    }
    let status = status.inspect_err(|_| {
        let _ = fs::remove_file(partial);
    })?;
    if status.code() == Some(CURL_TIMED_OUT) {
        let _ = fs::remove_file(partial);
        return Err((format!("{url}: {DOWNLOAD_TOO_LONG} the {seconds} s that the apt step has left"), false));
    }
    if !status.success() {
        let _ = fs::remove_file(partial);
        return Err((format!("{url}: {program} failed: {}", said.trim()), true));
    }
    Ok(())
}

/// One index file of a release: where it is, and the digest that the `Release` file gives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexRef {
    /// `jammy` or `jammy-updates`.
    pub dist: String,
    /// The address of the release, with the path of the file left off.
    pub base: String,
    /// `main/binary-amd64/Packages.gz` or `Contents-amd64.gz`.
    pub path: String,
    pub digest: String,
}

impl IndexRef {
    /// The name a person reads: `Contents-amd64.gz of jammy-updates`.
    pub fn name(&self) -> String {
        format!("{} of {}", self.path, self.dist)
    }

    /// The first digits of the digest: the name of a file.
    pub fn short(&self) -> String {
        self.digest.chars().take(12).collect()
    }
}

/// The words of the error line of a file that has another digest than its `Release` file lists.
const WRONG_DIGEST: &str = "the digest is";

/// The address under which the mirror keeps the file under the name of its digest. A mirror that serves the `Release` file of
/// a newer state than its index files still serves this copy.
fn by_hash_url(index: &IndexRef) -> String {
    let folder = index.path.rsplit_once('/').map(|(folder, _)| format!("{folder}/")).unwrap_or_default();
    format!("{}/{folder}by-hash/SHA256/{}", index.base, index.digest)
}

/// `url` to `file`, kept only when its SHA-256 is the digest of `index`.
fn fetch_checked(url: &str, file: &Path, index: &IndexRef, seconds: u64) -> Result<(), String> {
    download(url, file, seconds)?;
    let found = crate::runtime::sha256(file)?;
    if found != index.digest {
        let _ = fs::write(file, b"");
        return Err(format!("{url}: {WRONG_DIGEST} {found}, the Release file says {}", index.digest));
    }
    Ok(())
}

/// One index file of the mirror, kept in `folder` under its digest. Only a file with the digest of the `Release` file is used. A
/// file with another digest at its address makes the copy under the name of its digest the next try, with a line in `say`.
pub fn fetch_index(index: &IndexRef, folder: &Path, seconds: u64, say: &mut dyn FnMut(String)) -> Result<PathBuf, String> {
    let file = folder.join(format!("{}.gz", index.digest));
    if file.is_file() && crate::runtime::sha256(&file).is_ok_and(|found| found == index.digest) {
        return Ok(file);
    }
    let first = match fetch_checked(&format!("{}/{}", index.base, index.path), &file, index, seconds) {
        Ok(()) => return Ok(file),
        Err(first) => first,
    };
    if !first.contains(WRONG_DIGEST) {
        return Err(first);
    }
    say(format!("{}: the mirror serves another file than its Release file lists: the copy under the name of the digest is read", index.name()));
    fetch_checked(&by_hash_url(index), &file, index, seconds).map(|()| file).map_err(|second| format!("{first}; {second}"))
}

/// What the `Release` files of an image say: the index files, in the order that later ones win.
pub struct Plan {
    pub packages: Vec<IndexRef>,
    pub contents: Vec<IndexRef>,
    /// The SHA-256 of the `Release` files, joined: what the answer was made from.
    pub release: String,
    /// How many `Release` files were downloaded for it.
    pub releases: usize,
}

/// Downloads the `Release` files of the image from `mirror` (a web address, or a `file://` folder) in at most `seconds` seconds
/// each, and names the package and contents indexes they list.
pub fn plan_mirror(mirror: &str, image: Image, folder: &Path, seconds: u64, say: &mut dyn FnMut(String)) -> Result<Plan, String> {
    crate::private::make_folder(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let (mut packages, mut contents, mut releases) = (Vec::new(), Vec::new(), Vec::new());
    for pocket in POCKETS {
        let dist = format!("{}{pocket}", image.codename);
        let release_file = folder.join(format!("Release-{dist}-{}", image.arch));
        download(&format!("{mirror}/dists/{dist}/Release"), &release_file, seconds)?;
        let text = fs::read_to_string(&release_file).map_err(|e| format!("{}: {e}", release_file.display()))?;
        releases.push(crate::runtime::sha256(&release_file)?);
        let digests = release_digests(&text);
        let base = format!("{mirror}/dists/{dist}");
        let mut wanted: Vec<(String, bool)> =
            AREAS.iter().map(|a| (format!("{a}/binary-{}/Packages.gz", image.arch), false)).collect();
        wanted.push((format!("Contents-{}.gz", image.arch), true));
        for (path, is_contents) in wanted {
            let Some(digest) = digests.get(&path) else {
                say(format!("{dist}: the Release file does not list {path}"));
                continue;
            };
            let index = IndexRef { dist: dist.clone(), base: base.clone(), path, digest: digest.clone() };
            if is_contents {
                contents.push(index);
            } else {
                packages.push(index);
            }
        }
    }
    if packages.is_empty() {
        return Err(format!("{}: no package index", image.name));
    }
    Ok(Plan { packages, contents, release: releases.join("+"), releases: releases.len() })
}

#[cfg(test)]
#[path = "apt_index_test.rs"]
mod tests;
