//! The subset filter on the real api.json: the closure, the leak guard, `main_only`, the hash, and that the filter by itself changes no
//! byte of what the generators write.

use std::collections::BTreeSet;

use indexmap::IndexMap;

use super::*;
use crate::api::{ApiData, SubsetData};
use crate::codegen::v2::{build_ir_from_api, CodeGenerator, CodegenConfig, PythonConfig};

fn api() -> ApiData {
    ApiData::from_str(include_str!("../../../../api.json")).expect("api.json parses")
}

/// The IR and the list of the subset `sync`, as api.json has them.
fn world() -> (CodegenIR, SubsetData) {
    let api = api();
    let version = api.get_latest_version_str().expect("api.json has a version");
    let spec = api
        .get_version(version)
        .expect("the version is there")
        .subsets
        .get("sync")
        .expect("api.json lists the subset `sync`")
        .clone();
    (build_ir_from_api(&api).expect("the IR builds"), spec)
}

fn type_names(ir: &CodegenIR) -> BTreeSet<String> {
    ir.structs
        .iter()
        .map(|s| s.name.clone())
        .chain(ir.enums.iter().map(|e| e.name.clone()))
        .chain(ir.type_aliases.iter().map(|a| a.name.clone()))
        .chain(ir.callback_typedefs.iter().map(|c| c.name.clone()))
        .chain(ir.type_to_module.keys().cloned())
        .collect()
}

fn leaks_of(result: Result<Subset, SubsetError>) -> Vec<Leak> {
    match result {
        Err(SubsetError::Leaks(leaks)) => leaks,
        Err(other) => panic!("expected leaks, got the error `{other}`"),
        Ok(s) => panic!("expected leaks, the subset has {} types", s.types().len()),
    }
}

/// Two outputs that must be the same, compared without printing megabytes: the first byte that differs, with its surroundings.
fn same(what: &str, left: &str, right: &str) {
    if left == right {
        return;
    }
    let at = left.bytes().zip(right.bytes()).position(|(a, b)| a != b).unwrap_or(left.len().min(right.len()));
    let around = |text: &str| {
        let from = at.saturating_sub(60);
        let to = (at + 60).min(text.len());
        // the cut may fall inside a character
        String::from_utf8_lossy(&text.as_bytes()[from..to]).into_owned()
    };
    panic!(
        "{what}: the output differs at byte {at} ({} against {} bytes)\nfull IR : {:?}\nfiltered: {:?}",
        left.len(),
        right.len(),
        around(left),
        around(right)
    );
}

#[test]
fn every_module_through_the_filter_is_the_full_ir_and_every_generator_writes_the_same_bytes() {
    let ir = build_ir_from_api(&api()).expect("the IR builds");
    let modules: Vec<String> = ir
        .type_to_module
        .values()
        .chain(ir.module_docs.keys())
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let spec = SubsetData { library: "everything".to_string(), modules, ..SubsetData::default() };
    let all = cut(&ir, "everything", &spec, false).expect("every module cuts");
    let filtered = &all.ir;

    assert_eq!(filtered.structs.len(), ir.structs.len(), "structs");
    assert_eq!(filtered.enums.len(), ir.enums.len(), "enums");
    assert_eq!(filtered.functions.len(), ir.functions.len(), "functions");
    assert_eq!(filtered.type_aliases.len(), ir.type_aliases.len(), "type aliases");
    assert_eq!(filtered.callback_typedefs.len(), ir.callback_typedefs.len(), "callback typedefs");
    assert_eq!(filtered.constants.len(), ir.constants.len(), "constants");
    assert_eq!(filtered.type_to_module, ir.type_to_module, "type_to_module");
    assert_eq!(filtered.type_to_external, ir.type_to_external, "type_to_external");
    assert_eq!(filtered.module_docs, ir.module_docs, "module_docs");
    assert_eq!(filtered.api_version, ir.api_version, "api_version");
    assert_eq!(all.abi_hash, abi_hash(&ir), "the ABI hash of the whole API");
    assert!(all.foreign_functions_left_out.is_empty(), "nothing is left out: {:?}", all.foreign_functions_left_out);

    for (what, config) in [
        ("C header", CodegenConfig::c_header()),
        ("dll internal", CodegenConfig::dll_internal()),
        ("dll dynamic", CodegenConfig::dll_dynamic()),
    ] {
        let a = CodeGenerator::generate(&ir, &config).expect("the full IR generates");
        let b = CodeGenerator::generate(filtered, &config).expect("the filtered IR generates");
        same(what, &a, &b);
    }
    let python = PythonConfig::python_extension();
    let a = crate::codegen::v2::lang_python::PythonGenerator.generate_python(&ir, &python).expect("the full IR generates");
    let b = crate::codegen::v2::lang_python::PythonGenerator.generate_python(filtered, &python).expect("the filtered IR generates");
    same("python", &a, &b);
}

#[test]
fn the_sync_subset_holds_the_storage_module_and_what_it_needs_and_no_gui_type() {
    let (ir, spec) = world();
    let s = subset_ir(&ir, "sync", &spec).unwrap_or_else(|e| panic!("{e}"));

    for own in ["SyncFolder", "SyncClient", "StorageSpace", "SyncError", "StorageDrive"] {
        assert!(s.own_types.contains(own), "{own} is a class of the module storage");
    }
    for base in ["String", "RefAny", "RefCount"] {
        assert!(s.foreign_types.contains(base), "{base} is a base type");
    }
    // every type of the module storage is in, containers over its types with them
    for (name, module) in &ir.type_to_module {
        if module == "storage" {
            assert!(s.own_types.contains(name), "{name} is filed under storage and is not in the subset");
        }
    }
    // the GUI is not
    let types = s.types();
    for t in ["ResumeCallback", "ResumeCallbackType", "CallbackInfo", "Dom", "StyledDom", "Window"] {
        assert!(!types.contains(t), "{t} must not be in the subset");
    }
    for t in &types {
        let module = s.ir.type_to_module.get(t).map(String::as_str).unwrap_or("");
        assert!(!GUI_MODULES.contains(&module), "{t} is in the GUI module {module}");
    }
    // the function that needs the GUI stays with the main library, its neighbours stay
    let c_names: BTreeSet<&str> = s.ir.functions.iter().map(|f| f.c_name.as_str()).collect();
    assert!(!c_names.contains("AzSyncFolder_setOnEvent"), "main_only leaves set_on_event out");
    assert!(c_names.contains("AzSyncFolder_syncNow"), "the other functions of SyncFolder stay");
    assert!(c_names.contains("AzString_delete"), "the base types keep their trait functions");
    assert_eq!(s.main_only, ["SyncFolder.set_on_event"]);
    assert_ne!(s.abi_hash, abi_hash(&ir), "the subset has an ABI hash of its own");
}

#[test]
fn the_filtered_ir_is_closed_every_type_a_kept_type_or_function_names_is_kept() {
    let (ir, spec) = world();
    let s = subset_ir(&ir, "sync", &spec).unwrap_or_else(|e| panic!("{e}"));
    let all = type_names(&ir);
    let kept = type_names(&s.ir);
    for t in &kept {
        for r in type_refs(&s.ir, t) {
            assert!(!all.contains(&r) || kept.contains(&r), "{t} names {r}, which the subset left out");
        }
    }
    for f in &s.ir.functions {
        assert!(kept.contains(&f.class_name), "{} belongs to {}, which the subset left out", f.c_name, f.class_name);
        for r in function_refs(f) {
            assert!(!all.contains(&r) || kept.contains(&r), "{} names {r}, which the subset left out", f.c_name);
        }
    }
    assert!(kept.len() < all.len() / 10, "the subset is a small part of the API ({} of {} types)", kept.len(), all.len());
}

#[test]
fn without_main_only_the_resume_callback_is_a_leak_and_the_path_to_it_is_named() {
    let (ir, mut spec) = world();
    spec.main_only.clear();
    let leaks = leaks_of(subset_ir(&ir, "sync", &spec));
    let leak = leaks.iter().find(|l| l.offender == "ResumeCallback").unwrap_or_else(|| {
        panic!("ResumeCallback is not among the leaks: {:?}", leaks.iter().map(|l| l.offender.as_str()).collect::<Vec<_>>())
    });
    assert_eq!(leak.kind, LeakKind::ForeignType);
    assert_eq!(leak.path, ["SyncFolder", "SyncFolder.set_on_event", "ResumeCallback"]);
    assert_eq!(leak.reaches.first().map(String::as_str), Some("ResumeCallback"), "the path to the GUI starts at the offender");
    assert!(leak.reaches.len() > 1, "ResumeCallback reaches a GUI type: {:?}", leak.reaches);
    let text = leak.to_string();
    assert!(text.contains("SyncFolder -> SyncFolder.set_on_event -> ResumeCallback"), "the message names the path: {text}");
}

#[test]
fn the_error_type_of_the_module_is_a_leak_until_the_list_names_it_in_types() {
    let (ir, mut spec) = world();
    assert_eq!(spec.types, ["SyncError"], "api.json lists the error type of the module storage, which is filed under `error`");
    let own = subset_ir(&ir, "sync", &spec).unwrap_or_else(|e| panic!("{e}"));
    assert!(own.own_types.contains("SyncError"), "a type in the list of types is the subset's own");
    assert!(own.foreign_types.contains("ResultStringSyncError"), "the containers of an own type come with it");

    spec.types.clear();
    let leaks = leaks_of(subset_ir(&ir, "sync", &spec));
    let leak = leaks.iter().find(|l| l.offender == "SyncError").unwrap_or_else(|| panic!("SyncError is not among the leaks: {leaks:?}"));
    assert_eq!(leak.kind, LeakKind::ForeignType);
    assert_eq!(leak.module, "error");
}

#[test]
fn a_base_type_of_the_gui_is_a_leak_even_when_the_list_names_it() {
    let (ir, mut spec) = world();
    spec.base_types.push("Dom".to_string());
    let leaks = leaks_of(subset_ir(&ir, "sync", &spec));
    assert!(
        leaks.iter().any(|l| l.offender == "Dom" && matches!(&l.kind, LeakKind::GuiModule(m) if m == "dom")),
        "Dom is in the GUI module dom: {leaks:?}"
    );
}

#[test]
fn a_list_that_names_what_does_not_exist_is_refused_with_the_name() {
    let (ir, spec) = world();
    let with = |change: &dyn Fn(&mut SubsetData)| {
        let mut s = spec.clone();
        change(&mut s);
        subset_ir(&ir, "sync", &s).expect_err("the list is wrong")
    };
    assert_eq!(with(&|s| s.modules.clear()), SubsetError::NoModules);
    assert_eq!(with(&|s| s.modules.push("nonesuch".into())), SubsetError::UnknownModule("nonesuch".into()));
    assert_eq!(with(&|s| s.modules = vec!["dom".into()]), SubsetError::GuiModule("dom".into()));
    assert_eq!(with(&|s| s.types.push("NoSuchType".into())), SubsetError::UnknownType("NoSuchType".into()));
    assert_eq!(with(&|s| s.base_types.push("NoSuchType".into())), SubsetError::UnknownBaseType("NoSuchType".into()));
    assert_eq!(with(&|s| s.main_only.push("SyncFolder".into())), SubsetError::BadMainOnly("SyncFolder".into()));
    assert_eq!(with(&|s| s.main_only.push("SyncFolder.no_such_method".into())), SubsetError::UnknownMainOnly("SyncFolder.no_such_method".into()));
    // a function of a class that is not the subset's own cannot be named: the main library has it anyway
    assert_eq!(with(&|s| s.main_only.push("String.new".into())), SubsetError::UnknownMainOnly("String.new".into()));
    for library in ["", "Azlin-Sync", "1sync", "azul"] {
        assert_eq!(with(&|s| s.library = library.to_string()), SubsetError::BadLibrary(library.to_string()));
    }
}

#[test]
fn the_library_stem_rule() {
    for ok in ["azlin_sync", "a", "sync2"] {
        assert!(library_is_valid(ok), "{ok}");
    }
    for bad in ["", "_sync", "Sync", "azlin-sync", "azlin sync", "azul"] {
        assert!(!library_is_valid(bad), "{bad}");
    }
}

#[test]
fn the_hash_ignores_a_gui_type_and_follows_a_base_type_and_an_own_type() {
    let (ir, spec) = world();
    let base = subset_ir(&ir, "sync", &spec).expect("the subset cuts").abi_hash;
    let extra = |name: &str| FieldDef { name: name.to_string(), type_name: "u8".to_string(), doc: None, is_public: true, ref_kind: FieldRefKind::Owned };
    let hash_after_adding_a_field_to = |type_name: &str| {
        let mut changed = ir.clone();
        changed.structs.iter_mut().find(|s| s.name == type_name).unwrap_or_else(|| panic!("{type_name} is a struct")).fields.push(extra("added_for_the_test"));
        (abi_hash(&changed), subset_ir(&changed, "sync", &spec).expect("the subset still cuts").abi_hash)
    };
    // a type of the GUI: the hash of the whole API moves, the hash of the subset does not
    let (whole, subset) = hash_after_adding_a_field_to("Dom");
    assert_ne!(whole, abi_hash(&ir), "the change is a change of the whole API");
    assert_eq!(subset, base, "a GUI type is not in the subset");
    // a base type and the subset's own class: the hash of the subset moves
    let (_, subset) = hash_after_adding_a_field_to("RefAny");
    assert_ne!(subset, base, "RefAny is a base type");
    let (_, subset) = hash_after_adding_a_field_to("SyncFolder");
    assert_ne!(subset, base, "SyncFolder is the subset's own class");
}

#[test]
fn the_lists_of_api_json_fit_together_and_every_subset_cuts() {
    let api = api();
    let version = api.get_latest_version_str().expect("api.json has a version");
    let subsets = &api.get_version(version).expect("the version is there").subsets;
    assert!(subsets.contains_key("sync"), "api.json lists the subset sync");
    assert_eq!(check_set(subsets), Vec::<String>::new());
    let ir = build_ir_from_api(&api).expect("the IR builds");
    for (name, spec) in subsets {
        subset_ir(&ir, name, spec).unwrap_or_else(|e| panic!("subset {name}: {e}"));
    }
}

#[test]
fn a_module_in_two_subsets_and_a_library_used_twice_are_found() {
    let one = SubsetData { library: "azlin_sync".into(), modules: vec!["storage".into()], ..SubsetData::default() };
    let other = SubsetData { library: "azlin_sync".into(), modules: vec!["storage".into(), "uuid".into()], ..SubsetData::default() };
    let subsets: IndexMap<String, SubsetData> = IndexMap::from([("sync".to_string(), one), ("more".to_string(), other)]);
    let problems = check_set(&subsets);
    assert_eq!(problems.len(), 2, "{problems:?}");
    assert!(problems.iter().any(|p| p.contains("module `storage`") && p.contains("`sync` and `more`")), "{problems:?}");
    assert!(problems.iter().any(|p| p.contains("library `azlin_sync`")), "{problems:?}");
    let a = SubsetData { library: "lib_a".into(), modules: vec!["uuid".into()], types: vec!["SyncError".into()], ..SubsetData::default() };
    let b = SubsetData { library: "lib_b".into(), modules: vec!["zip".into()], types: vec!["SyncError".into()], ..SubsetData::default() };
    let both: IndexMap<String, SubsetData> = IndexMap::from([("a".to_string(), a), ("b".to_string(), b)]);
    let problems = check_set(&both);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("type `SyncError`") && problems[0].contains("`a` and `b`"), "{problems:?}");
    let bad_name: IndexMap<String, SubsetData> = IndexMap::from([("Sync_1".to_string(), SubsetData::default())]);
    assert_eq!(check_set(&bad_name).len(), 1);
}

#[test]
fn a_module_that_is_cut_on_its_own_reports_leaks_or_cuts_and_never_fails_otherwise() {
    let (ir, spec) = world();
    for module in ["uuid", "zip", "json", "iroh", "http", "file"] {
        let own = SubsetData { library: format!("lib_{module}"), modules: vec![module.to_string()], base_types: spec.base_types.clone(), ..SubsetData::default() };
        match subset_ir(&ir, module, &own) {
            Ok(s) => assert!(!s.own_types.is_empty(), "{module} has types"),
            Err(SubsetError::Leaks(leaks)) => {
                assert!(!leaks.is_empty());
                for leak in &leaks {
                    assert!(!leak.path.is_empty() && leak.path.last() == Some(&leak.offender), "the path of {} ends at it: {:?}", leak.offender, leak.path);
                }
            }
            Err(other) => panic!("{module}: {other}"),
        }
    }
}
