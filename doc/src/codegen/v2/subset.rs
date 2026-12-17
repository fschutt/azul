//! Subsets of the generated API: a list of api.json modules that is built into a library of its own.
//!
//! A subset is a name, a C library stem, a list of modules and a few single types (`api.json#subsets`, see [`crate::api::SubsetData`]). [`subset_ir`] cuts the
//! codegen IR down to what the modules need: their types, the types these reach, and the functions that stay inside that set. Every
//! generator then runs unchanged on the result, and the C symbols keep the prefix `Az`, so one binding works with the main library and
//! with the subset library alike.
//!
//! # The cut is made on types
//!
//! The module graph of api.json has no cut: nearly every module reaches `callbacks`, `dom` and `css`. The type graph has one. A type
//! belongs to the subset when its module is listed (after the relocation of containers that [`ModulePlan`] does: `StorageObjectInfoVec`
//! follows `StorageObjectInfo`), or it is named in `types` (`SyncError` is filed under `error`). The closure then follows
//!
//! - the fields, variant payloads, alias targets and callback arguments of every type in it, and
//! - the arguments and the return type of every function of the subset's own classes.
//!
//! A type of another module that the closure reaches is allowed in three cases only.
//!
//! 1. It is a base type of the subset (`base_types`), or reached from one through fields (`String` brings `U8Vec`).
//! 2. It is a container (an option, a result or a vec by shape, [`TypeCategory`]) whose payload types are allowed. Its destructor
//!    satellites come with it.
//! 3. It is such a satellite of a container.
//!
//! Anything else is a leak, and the check fails with the path from the subset's own class to the offender
//! (`SyncFolder -> SyncFolder.set_on_event -> ResumeCallback`). A function of an own class that cannot stay in the subset must be named in
//! `main_only`; the filter never drops a function of the subset's own classes silently. A type that is defined in `azul_layout` or in
//! `azul_dll`, or that belongs to a GUI module (`window`, `dom`, `css`, `gl`, `widgets`, `app`), is a leak even when it is named as a
//! base type.
//!
//! The functions of a type that is not the subset's own (`String`, `RefAny`) stay when every type of their signature is in the closure.
//! The others are left out of the subset and listed, so a review sees them.
//!
//! # The hash
//!
//! The ABI hash of a subset is [`abi_hash`] over the filtered IR, the same function the main library uses. A change to a GUI type does
//! not change it. A change to a base type changes every subset that has it.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;

use super::abi_guard::abi_hash;
use super::ir::*;
use super::module_plan::{base_type_name, type_refs, ModulePlan};
use crate::api::SubsetData;

/// The modules of the GUI. A subset never reaches one of them, not even through a base type.
pub static GUI_MODULES: &[&str] = &["window", "dom", "css", "gl", "widgets", "app"];

/// The crates that define GUI types, or types of the host. A subset's closure holds only types of `azul_css`, `azul_core` and of its own
/// engine crate.
pub static FORBIDDEN_CRATES: &[&str] = &["azul_layout", "azul_dll"];

/// The names of a subset's library that the main library owns.
pub static RESERVED_LIBRARIES: &[&str] = &["azul"];

/// Why a type is a leak.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LeakKind {
    /// A type of another module that is no base type, no container of allowed types and no destructor satellite of one.
    ForeignType,
    /// The type belongs to a GUI module (the name of the module).
    GuiModule(String),
    /// The type is defined in a crate a subset must not hold (the name of the crate).
    ForbiddenCrate(String),
}

/// One type that the closure of a subset must not hold, with the way it was reached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leak {
    /// The type that must not be in the subset.
    pub offender: String,
    /// What is wrong with it.
    pub kind: LeakKind,
    /// The module the offender belongs to.
    pub module: String,
    /// From the subset's own class to the offender: types, and `Class.method` for a function's signature.
    pub path: Vec<String>,
    /// From the offender to the nearest GUI type, when there is one: `[offender, ..., gui type]`.
    pub reaches: Vec<String>,
}

impl fmt::Display for Leak {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.kind {
            LeakKind::ForeignType => write!(
                f,
                "`{}` (module `{}`) is neither a base type of the subset nor a container of allowed types",
                self.offender, self.module
            )?,
            LeakKind::GuiModule(m) => write!(f, "`{}` belongs to the GUI module `{m}`", self.offender)?,
            LeakKind::ForbiddenCrate(c) => write!(f, "`{}` is defined in the crate `{c}`, which a subset must not hold", self.offender)?,
        }
        write!(f, ". Path: {}", self.path.join(" -> "))?;
        if self.reaches.len() > 1 {
            write!(f, ". From there it reaches the GUI: {}", self.reaches.join(" -> "))?;
        }
        Ok(())
    }
}

/// What is wrong with a subset's list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubsetError {
    /// The list of modules is empty.
    NoModules,
    /// A module that no type of the IR belongs to.
    UnknownModule(String),
    /// A module of the GUI.
    GuiModule(String),
    /// A type in `types` that the IR does not define.
    UnknownType(String),
    /// A base type that the IR does not define.
    UnknownBaseType(String),
    /// A `main_only` entry that is not written `Class.method`.
    BadMainOnly(String),
    /// A `main_only` entry that names no function of the subset's own classes.
    UnknownMainOnly(String),
    /// A library stem that is empty, has characters other than `a-z`, `0-9` and `_`, or is one the main library owns.
    BadLibrary(String),
    /// The closure reaches types it must not hold.
    Leaks(Vec<Leak>),
}

impl fmt::Display for SubsetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoModules => write!(f, "the list of modules is empty"),
            Self::UnknownModule(m) => write!(f, "module `{m}` has no type in api.json"),
            Self::GuiModule(m) => write!(f, "module `{m}` is a GUI module and cannot be in a subset"),
            Self::UnknownType(t) => write!(f, "type `{t}` in the list of types is not a type of api.json"),
            Self::UnknownBaseType(t) => write!(f, "base type `{t}` is not a type of api.json"),
            Self::BadMainOnly(e) => write!(f, "main_only entry `{e}` is not written `Class.method`"),
            Self::UnknownMainOnly(e) => write!(f, "main_only entry `{e}` is not a function of a class of the subset's modules"),
            Self::BadLibrary(l) => write!(
                f,
                "library `{l}` must be lower case letters, digits and `_` (starting with a letter) and not the main library's name"
            ),
            Self::Leaks(leaks) => {
                write!(f, "the closure reaches {} type(s) a subset must not hold:", leaks.len())?;
                for leak in leaks {
                    write!(f, "\n  {leak}")?;
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for SubsetError {}

/// A subset, cut out of the IR.
#[derive(Debug, Clone)]
pub struct Subset {
    /// The name in `api.json#subsets`.
    pub name: String,
    /// The C library stem.
    pub library: String,
    /// The IR of the subset: the types and functions the generators read.
    pub ir: CodegenIR,
    /// The types of the subset's modules (after the relocation of containers).
    pub own_types: BTreeSet<String>,
    /// The types of other modules in the closure: the base types and what they reach, the containers and their satellites.
    pub foreign_types: BTreeSet<String>,
    /// The functions of the subset's own classes that `main_only` leaves out, `Class.method`.
    pub main_only: Vec<String>,
    /// The functions of foreign types that do not stay inside the closure (the C names), left out.
    pub foreign_functions_left_out: Vec<String>,
    /// The ABI hash of the filtered IR.
    pub abi_hash: u64,
}

impl Subset {
    /// Every type of the subset.
    pub fn types(&self) -> BTreeSet<String> {
        self.own_types.union(&self.foreign_types).cloned().collect()
    }
}

/// What the closure needs to know about a type.
#[derive(Debug, Clone)]
struct TypeInfo {
    /// The module after the relocation of containers.
    module: String,
    /// The crate of the external path (`azul_core::refany::RefAny` is `azul_core`).
    krate: Option<String>,
    category: TypeCategory,
    /// A callback typedef: a function pointer type.
    callback_typedef: bool,
}

impl TypeInfo {
    fn container(&self) -> bool {
        matches!(self.category, TypeCategory::Vec | TypeCategory::Option | TypeCategory::Result)
    }

    /// A destructor or clone callback, or a function pointer type: it comes with the container or the class that has it.
    fn satellite(&self) -> bool {
        self.callback_typedef || self.category == TypeCategory::DestructorOrClone
    }
}

fn crate_of(external_path: Option<&str>) -> Option<String> {
    external_path.and_then(|p| p.split("::").next()).filter(|c| !c.is_empty()).map(str::to_string)
}

/// The signature types of a function: its arguments and its return type, as bare names.
fn function_refs(f: &FunctionDef) -> Vec<String> {
    let mut out: Vec<String> = f.args.iter().map(|a| base_type_name(&a.type_name)).collect();
    if let Some(r) = &f.return_type {
        out.push(base_type_name(r));
    }
    out
}

/// `Class.method` of a function.
fn function_label(f: &FunctionDef) -> String {
    format!("{}.{}", f.class_name, f.method_name)
}

/// The library stem rule: lower case letters, digits and `_`, starting with a letter, not a name of the main library.
pub fn library_is_valid(library: &str) -> bool {
    let mut chars = library.chars();
    let starts_with_letter = chars.next().is_some_and(|c| c.is_ascii_lowercase());
    starts_with_letter
        && library.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        && !RESERVED_LIBRARIES.contains(&library)
}

/// The walk over the type graph. It owns the lookups so the closure reads like the rules in the module docs.
struct Walk<'a> {
    ir: &'a CodegenIR,
    spec: &'a SubsetData,
    /// Whether the GUI modules and the crates of the host are leaks. Off only for the test that every module together is the full IR.
    guard: bool,
    info: BTreeMap<String, TypeInfo>,
    /// The functions of a class, in IR order.
    functions: BTreeMap<&'a str, Vec<&'a FunctionDef>>,
    /// The references of a type, computed once.
    refs: BTreeMap<String, Vec<String>>,
    /// The base types and everything they reach through fields.
    base: BTreeSet<String>,
    /// Whether a foreign type may be mentioned (container rule), computed once.
    allowed: BTreeMap<String, bool>,
}

impl<'a> Walk<'a> {
    fn new(ir: &'a CodegenIR, spec: &'a SubsetData, guard: bool) -> Self {
        let plan = ModulePlan::build(ir);
        let mut info = BTreeMap::new();
        let mut add = |name: &str, module: &str, external: Option<&str>, category: TypeCategory, callback_typedef: bool| {
            info.entry(name.to_string()).or_insert_with(|| TypeInfo {
                module: plan.api_module_of(name).unwrap_or(module).to_string(),
                krate: crate_of(external),
                category,
                callback_typedef,
            });
        };
        for s in &ir.structs {
            add(&s.name, &s.module, s.external_path.as_deref(), s.category, false);
        }
        for e in &ir.enums {
            add(&e.name, &e.module, e.external_path.as_deref(), e.category, false);
        }
        for a in &ir.type_aliases {
            add(&a.name, &a.module, a.external_path.as_deref(), TypeCategory::TypeAlias, false);
        }
        for c in &ir.callback_typedefs {
            add(&c.name, &c.module, c.external_path.as_deref(), TypeCategory::CallbackTypedef, true);
        }
        // a class that api.json lists with functions only (no fields, no variants) is no struct or enum of the IR, but its functions are in it
        for (name, module) in &ir.type_to_module {
            add(name, module, ir.type_to_external.get(name).map(String::as_str), TypeCategory::Regular, false);
        }
        let mut functions: BTreeMap<&str, Vec<&FunctionDef>> = BTreeMap::new();
        for f in &ir.functions {
            functions.entry(f.class_name.as_str()).or_default().push(f);
        }
        Self { ir, spec, guard, info, functions, refs: BTreeMap::new(), base: BTreeSet::new(), allowed: BTreeMap::new() }
    }

    fn known(&self, name: &str) -> bool {
        self.info.contains_key(name)
    }

    fn module_of(&self, name: &str) -> &str {
        self.info.get(name).map_or("", |i| i.module.as_str())
    }

    fn own(&self, name: &str) -> bool {
        self.info.get(name).is_some_and(|i| self.spec.modules.iter().any(|m| *m == i.module)) || self.spec.types.iter().any(|t| t == name)
    }

    fn type_refs(&mut self, name: &str) -> Vec<String> {
        if let Some(r) = self.refs.get(name) {
            return r.clone();
        }
        let mut out: Vec<String> = Vec::new();
        for r in type_refs(self.ir, name) {
            if r != name && self.known(&r) && !out.contains(&r) {
                out.push(r);
            }
        }
        self.refs.insert(name.to_string(), out.clone());
        out
    }

    /// The base types and everything they reach through fields. A base type that the IR does not define is an error.
    fn compute_base(&mut self) -> Result<(), SubsetError> {
        let mut queue: VecDeque<String> = VecDeque::new();
        for b in &self.spec.base_types {
            if !self.known(b) {
                return Err(SubsetError::UnknownBaseType(b.clone()));
            }
            if self.base.insert(b.clone()) {
                queue.push_back(b.clone());
            }
        }
        while let Some(t) = queue.pop_front() {
            for r in self.type_refs(&t) {
                if self.base.insert(r.clone()) {
                    queue.push_back(r);
                }
            }
        }
        Ok(())
    }

    /// May the subset mention `name`, when it is not its own? A base type, or a container whose payload types are allowed.
    fn allowed(&mut self, name: &str) -> bool {
        if !self.known(name) {
            return true; // a primitive
        }
        if self.own(name) || self.base.contains(name) {
            return true;
        }
        if let Some(&known) = self.allowed.get(name) {
            return known;
        }
        let container = self.info.get(name).is_some_and(TypeInfo::container);
        if !container {
            self.allowed.insert(name.to_string(), false);
            return false;
        }
        // a container that points to itself through a satellite is allowed while it is being decided
        self.allowed.insert(name.to_string(), true);
        let payloads: Vec<String> = self.type_refs(name).into_iter().filter(|r| !self.info.get(r).is_some_and(TypeInfo::satellite)).collect();
        let ok = payloads.iter().all(|p| self.allowed(p));
        self.allowed.insert(name.to_string(), ok);
        ok
    }

    /// The GUI type that the type graph reaches from `from` first, with the path to it: `[from, ..., gui type]`. Empty when there is none.
    fn reach_gui(&mut self, from: &str) -> Vec<String> {
        let mut parent: BTreeMap<String, String> = BTreeMap::new();
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut queue: VecDeque<String> = VecDeque::new();
        seen.insert(from.to_string());
        queue.push_back(from.to_string());
        while let Some(t) = queue.pop_front() {
            if t != from && self.gui_reason(&t).is_some() {
                let mut path = vec![t.clone()];
                let mut cur = t;
                while let Some(p) = parent.get(&cur) {
                    path.push(p.clone());
                    cur = p.clone();
                }
                path.reverse();
                return path;
            }
            for r in self.type_refs(&t) {
                if seen.insert(r.clone()) {
                    parent.insert(r.clone(), t.clone());
                    queue.push_back(r);
                }
            }
        }
        Vec::new()
    }

    /// Why a type belongs to the GUI, when it does (its module is one of [`GUI_MODULES`], or its crate is one of [`FORBIDDEN_CRATES`]).
    fn gui_reason(&self, name: &str) -> Option<LeakKind> {
        if !self.guard {
            return None;
        }
        let info = self.info.get(name)?;
        if GUI_MODULES.contains(&info.module.as_str()) {
            return Some(LeakKind::GuiModule(info.module.clone()));
        }
        match &info.krate {
            Some(c) if FORBIDDEN_CRATES.contains(&c.as_str()) => Some(LeakKind::ForbiddenCrate(c.clone())),
            _ => None,
        }
    }

    fn leak(&mut self, offender: &str, kind: LeakKind, via: &BTreeMap<String, String>, label: Option<&str>) -> Leak {
        let mut path = vec![offender.to_string()];
        let mut label = label.map(str::to_string);
        while let Some(l) = label.take() {
            path.push(l.clone());
            let cur = match l.split_once('.') {
                Some((class, _)) => {
                    path.push(class.to_string());
                    class.to_string()
                }
                None => l.clone(),
            };
            label = via.get(&cur).cloned();
        }
        path.reverse();
        let reaches = self.reach_gui(offender);
        Leak { offender: offender.to_string(), kind, module: self.module_of(offender).to_string(), path, reaches }
    }
}

/// Cut `ir` down to the subset `spec` describes.
///
/// # Errors
///
/// [`SubsetError`] when the list is wrong (an unknown module, base type or `main_only` function, a GUI module, a bad library stem)
/// or when the closure reaches a type a subset must not hold. The leaks are all listed, each with its path.
pub fn subset_ir(ir: &CodegenIR, name: &str, spec: &SubsetData) -> Result<Subset, SubsetError> {
    cut(ir, name, spec, true)
}

/// [`subset_ir`] with the guard against the GUI switched off when `guard` is false: a list of every module, which holds the GUI too,
/// then cuts nothing away. The tests use it to show that the filter itself changes no byte of what the generators write.
fn cut(ir: &CodegenIR, name: &str, spec: &SubsetData, guard: bool) -> Result<Subset, SubsetError> {
    if !library_is_valid(&spec.library) {
        return Err(SubsetError::BadLibrary(spec.library.clone()));
    }
    if spec.modules.is_empty() {
        return Err(SubsetError::NoModules);
    }
    let known_modules: BTreeSet<&str> = ir.type_to_module.values().map(String::as_str).chain(ir.module_docs.keys().map(String::as_str)).collect();
    for m in &spec.modules {
        if guard && GUI_MODULES.contains(&m.as_str()) {
            return Err(SubsetError::GuiModule(m.clone()));
        }
        if !known_modules.contains(m.as_str()) {
            return Err(SubsetError::UnknownModule(m.clone()));
        }
    }
    let mut walk = Walk::new(ir, spec, guard);
    if let Some(unknown) = spec.types.iter().find(|t| !walk.known(t)) {
        return Err(SubsetError::UnknownType(unknown.clone()));
    }
    walk.compute_base()?;

    // main_only: `Class.method` of a class of the modules
    let mut main_only: BTreeSet<(String, String)> = BTreeSet::new();
    for entry in &spec.main_only {
        let Some((class, method)) = entry.split_once('.') else {
            return Err(SubsetError::BadMainOnly(entry.clone()));
        };
        if class.is_empty() || method.is_empty() || method.contains('.') {
            return Err(SubsetError::BadMainOnly(entry.clone()));
        }
        let is_function = walk.own(class) && walk.functions.get(class).is_some_and(|fs| fs.iter().any(|f| f.method_name == method));
        if !is_function {
            return Err(SubsetError::UnknownMainOnly(entry.clone()));
        }
        main_only.insert((class.to_string(), method.to_string()));
    }

    // the closure: the own types first, in name order, then whatever they reach
    let seeds: Vec<String> = walk.info.iter().filter(|(n, _)| walk.own(n)).map(|(n, _)| n.clone()).collect();
    let mut keep: BTreeSet<String> = BTreeSet::new();
    let mut via: BTreeMap<String, String> = BTreeMap::new();
    let mut queue: VecDeque<String> = VecDeque::new();
    let mut leaks: Vec<Leak> = Vec::new();
    let mut leaking: BTreeSet<String> = BTreeSet::new();
    for s in &seeds {
        if let Some(kind) = walk.gui_reason(s) {
            leaks.push(walk.leak(s, kind, &via, None));
            leaking.insert(s.clone());
            continue;
        }
        keep.insert(s.clone());
        queue.push_back(s.clone());
    }
    // the base types are in every subset, with what they reach
    let base: Vec<String> = walk.base.iter().cloned().collect();
    for b in &base {
        if let Some(kind) = walk.gui_reason(b) {
            leaks.push(walk.leak(b, kind, &via, None));
            leaking.insert(b.clone());
            continue;
        }
        if keep.insert(b.clone()) {
            via.entry(b.clone()).or_insert_with(|| "<base types>".to_string());
            queue.push_back(b.clone());
        }
    }
    while let Some(t) = queue.pop_front() {
        let own = walk.own(&t);
        let (container, satellite) = walk.info.get(&t).map_or((false, false), |i| (i.container(), i.satellite()));
        // (referenced type, what referenced it: a type or `Class.method`)
        let mut edges: Vec<(String, String)> = walk.type_refs(&t).into_iter().map(|r| (r, t.clone())).collect();
        if own {
            let fs: Vec<&FunctionDef> = walk.functions.get(t.as_str()).cloned().unwrap_or_default();
            for f in fs {
                if main_only.contains(&(f.class_name.clone(), f.method_name.clone())) {
                    continue;
                }
                for r in function_refs(f) {
                    if r != t && walk.known(&r) {
                        edges.push((r, function_label(f)));
                    }
                }
            }
        }
        for (r, label) in edges {
            if keep.contains(&r) || leaking.contains(&r) {
                continue;
            }
            let from_function = label.contains('.');
            // what a container or a satellite carries along is not asked for again: the payloads of a foreign container were asked at its
            // own turn, and a satellite has nothing but the container it belongs to
            let carried = !from_function && (!own || ((container || satellite) && walk.info.get(&r).is_some_and(TypeInfo::satellite)));
            if !carried && !walk.allowed(&r) {
                leaks.push(walk.leak(&r, LeakKind::ForeignType, &via, Some(&label)));
                leaking.insert(r);
                continue;
            }
            if let Some(kind) = walk.gui_reason(&r) {
                leaks.push(walk.leak(&r, kind, &via, Some(&label)));
                leaking.insert(r);
                continue;
            }
            via.insert(r.clone(), label);
            keep.insert(r.clone());
            queue.push_back(r);
        }
    }
    if !leaks.is_empty() {
        return Err(SubsetError::Leaks(leaks));
    }

    let own_types: BTreeSet<String> = keep.iter().filter(|t| walk.own(t)).cloned().collect();
    let foreign_types: BTreeSet<String> = keep.difference(&own_types).cloned().collect();

    // the functions: those of a kept class whose signature stays inside the closure, and not the ones `main_only` names
    let mut kept_functions: Vec<FunctionDef> = Vec::new();
    let mut left_out: Vec<String> = Vec::new();
    for f in &ir.functions {
        if !keep.contains(&f.class_name) {
            continue;
        }
        if walk.own(&f.class_name) && main_only.contains(&(f.class_name.clone(), f.method_name.clone())) {
            continue;
        }
        if function_refs(f).iter().all(|r| !walk.known(r) || keep.contains(r)) {
            kept_functions.push(f.clone());
        } else {
            left_out.push(f.c_name.clone());
        }
    }
    let main_only_names: Vec<String> = spec.main_only.clone();

    let mut modules_kept: BTreeSet<String> = spec.modules.iter().cloned().collect();
    for t in &keep {
        if let Some(m) = ir.type_to_module.get(t) {
            modules_kept.insert(m.clone());
        }
    }
    let filtered = CodegenIR {
        structs: ir.structs.iter().filter(|s| keep.contains(&s.name)).cloned().collect(),
        enums: ir.enums.iter().filter(|e| keep.contains(&e.name)).cloned().collect(),
        functions: kept_functions,
        type_aliases: ir.type_aliases.iter().filter(|a| keep.contains(&a.name)).cloned().collect(),
        constants: ir.constants.iter().filter(|c| spec.modules.contains(&c.module)).cloned().collect(),
        callback_typedefs: ir.callback_typedefs.iter().filter(|c| keep.contains(&c.name)).cloned().collect(),
        type_to_module: ir.type_to_module.iter().filter(|(t, _)| keep.contains(*t)).map(|(t, m)| (t.clone(), m.clone())).collect(),
        type_to_external: ir.type_to_external.iter().filter(|(t, _)| keep.contains(*t)).map(|(t, p)| (t.clone(), p.clone())).collect(),
        module_docs: ir.module_docs.iter().filter(|(m, _)| modules_kept.contains(*m)).map(|(m, d)| (m.clone(), d.clone())).collect(),
        api_version: ir.api_version.clone(),
        index: None,
    };
    let hash = abi_hash(&filtered);
    Ok(Subset {
        name: name.to_string(),
        library: spec.library.clone(),
        ir: filtered,
        own_types,
        foreign_types,
        main_only: main_only_names,
        foreign_functions_left_out: left_out,
        abi_hash: hash,
    })
}

/// What is wrong across the subsets of one api.json, in sentences: a module or a type in two subsets, a library stem used twice or the
/// main library's, a subset named like the main library. Empty when the lists fit together. [`subset_ir`] checks one subset on its own.
pub fn check_set(subsets: &indexmap::IndexMap<String, SubsetData>) -> Vec<String> {
    let mut problems = Vec::new();
    let mut module_owner: BTreeMap<&str, &str> = BTreeMap::new();
    let mut type_owner: BTreeMap<&str, &str> = BTreeMap::new();
    let mut library_owner: BTreeMap<&str, &str> = BTreeMap::new();
    for (name, spec) in subsets {
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') {
            problems.push(format!("subset name `{name}` must be lower case letters, digits and `-`"));
        }
        for m in &spec.modules {
            if let Some(other) = module_owner.insert(m.as_str(), name.as_str()) {
                problems.push(format!("module `{m}` is in the subsets `{other}` and `{name}`: a module belongs to one subset"));
            }
        }
        for t in &spec.types {
            if let Some(other) = type_owner.insert(t.as_str(), name.as_str()) {
                problems.push(format!("type `{t}` is in the subsets `{other}` and `{name}`: a type belongs to one subset"));
            }
        }
        if let Some(other) = library_owner.insert(spec.library.as_str(), name.as_str()) {
            problems.push(format!("library `{}` is the library of the subsets `{other}` and `{name}`", spec.library));
        }
    }
    problems
}

#[cfg(test)]
#[path = "subset_test.rs"]
mod tests;
