//! Main entry point for the documentation generation and management tool.
#![allow(unused)]
use std::{env, fs, path::PathBuf};

use anyhow::Context;
use dllgen::deploy::Config;
use reftest::RunRefTestsConfig;
use serde::Serialize;

pub mod api;
pub mod assemble_context;
pub mod autofix;
pub mod autotest;
pub mod bundle;
pub mod codegen;
pub mod css_palette;
pub mod dllgen;
pub mod doc_coverage;
pub mod docgen;
pub mod e2erun;
pub mod gene2e;
pub mod l10n;
pub mod lint_derives;
pub mod lint_examples;
pub mod lint_links;
pub mod lint_orphans;
pub mod live_templates;
pub mod marketing;
pub mod mobile;
pub mod patch;
pub mod print;
pub mod process_env;
pub mod reftest;
pub mod settings;
pub mod spec;
pub mod utils;

/// Locate the azul checkout.
///
/// `api.json` + `Cargo.toml` + `doc/` together identify it unambiguously; no
/// other tree has that shape. Returns the compile-time path as a last resort so
/// an in-tree `cargo run` from an odd working directory keeps behaving exactly
/// as before, even though that path may not exist for a downloaded binary —
/// commands that need the repo then fail on their own missing input, with a
/// message about the file they wanted rather than a panic here.
///
/// `mobile` deliberately does not depend on this: its scripts and templates are
/// compiled into the binary (see `mobile::assets`), which is what lets a
/// downloaded azul-doc build an APK for a crate outside the azul tree.
fn resolve_project_root(settings: &settings::ToolSettings) -> PathBuf {
    if let Some(dir) = &settings.azul_root {
        return dir.clone();
    }
    let looks_like_azul = |p: &std::path::Path| {
        p.join("api.json").is_file() && p.join("Cargo.toml").is_file() && p.join("doc").is_dir()
    };
    if let Ok(cwd) = env::current_dir() {
        let mut dir = Some(cwd.as_path());
        while let Some(d) = dir {
            if looks_like_azul(d) {
                return d.to_path_buf();
            }
            dir = d.parent();
        }
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(std::path::Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Serialize to pretty JSON with 4-space indentation (matching the original api.json format).
fn to_json_pretty_4space<T: serde::Serialize>(value: &T) -> serde_json::Result<String> {
    let mut buf = Vec::new();
    let formatter = serde_json::ser::PrettyFormatter::with_indent(b"    ");
    let mut ser = serde_json::Serializer::with_formatter(&mut buf, formatter);
    value.serialize(&mut ser)?;
    // serde_json always produces valid UTF-8
    Ok(String::from_utf8(buf).unwrap())
}

/// The patch folder for the one-item commands (`autofix add`, `autofix
/// remove`): created if missing and NEVER cleared, because these commands
/// run once per item and `autofix apply` once at the end - clearing kept one
/// of twenty-one adds on 2026-09-30 and one of eighteen removes on
/// 2026-10-01. Each command writes its own file names. Only the scan
/// (`autofix`) starts from an empty folder.
fn pending_patches_dir(project_root: &std::path::Path, tag: &str) -> anyhow::Result<std::path::PathBuf> {
    let patches_dir = project_root.join("target").join("autofix").join("patches");
    fs::create_dir_all(&patches_dir)?;
    let pending = fs::read_dir(&patches_dir)
        .map(|d| d.filter_map(|e| e.ok()).count())
        .unwrap_or(0);
    if pending > 0 {
        println!(
            "[{}] {} patch file(s) already in {} are kept; `autofix apply` applies them all",
            tag,
            pending,
            patches_dir.display()
        );
    }
    Ok(patches_dir)
}

fn main() -> anyhow::Result<()> {
    // The process environment is read ONCE, here; every command takes what it needs from
    // `settings` (see `settings.rs` for the variables, `process_env.rs` for the reader).
    let settings = process_env::read_settings();
    // What the engine crates ask of the environment (`AZ_LOG`, `AZ_SUPPRESS`, `AZ_PROFILE`,
    // `AZ_THEME`, ...), told to them once, as `App::create` does for an app: the engine that runs
    // inside this tool reads no environment itself.
    settings.install_libraries();

    // The azul checkout we operate on, resolved AT RUNTIME.
    //
    // This used to be `env!("CARGO_MANIFEST_DIR")` alone — an absolute path
    // baked in by whichever machine compiled the binary. Correct while azul-doc
    // is only ever `cargo run` from the checkout, and nonsense the moment it is
    // a downloaded CI artifact: it names a directory on somebody else's disk.
    // Search order: an explicit override, then upward from the working
    // directory, then the compile-time path IF it still exists.
    let project_root = resolve_project_root(&settings);
    let manifest_path = project_root.join("doc");
    let api_path = project_root.join("api.json");

    // The folder the tool was started in: a folder named on the command line is relative to it.
    let start_dir = env::current_dir().ok();

    // Historically every command assumed cwd == doc/. Keep that, but only when
    // the directory is real — chdir'ing into a stale compile-time path would
    // silently leave us wherever we were, which is worse than not trying.
    if manifest_path.is_dir() {
        let _ = std::env::set_current_dir(&manifest_path);
    }

    // Parse command line arguments
    let args: Vec<String> = env::args().collect();
    let args = args.iter().map(|s| s.as_str()).collect::<Vec<&str>>();

    match &args[1..] {
        ["print"] | ["print", ..] => {
            let api_json = load_api_json(&api_path)?;
            return print::handle_print_command(&api_json, &args[2..]);
        }
        ["normalize"] => {
            println!("[normalize] Normalizing api.json...\n");

            // Read original content first
            let original_content = fs::read_to_string(&api_path)?;
            let mut api_data = load_api_json(&api_path)?;

            // Normalize array types: [T; N] -> type: T, arraysize: N
            let array_count = api::normalize_array_types(&mut api_data);
            if array_count > 0 {
                println!("[array] Normalized {} array type fields", array_count);
            }

            // Normalize type_alias: "*mut c_void" -> target: "c_void", ref_kind: "mutptr"
            let type_alias_count = api::normalize_type_aliases(&mut api_data);
            if type_alias_count > 0 {
                println!(
                    "[TYPE_ALIAS] Normalized {} type alias entries",
                    type_alias_count
                );
            }

            // Normalize enum variant types: "*mut T" -> type: "T", ref_kind: "mutptr"
            let enum_variant_count = api::normalize_enum_variant_types(&mut api_data);
            if enum_variant_count > 0 {
                println!(
                    "[ENUM_VARIANT] Normalized {} enum variant type entries",
                    enum_variant_count
                );
            }

            // Remove duplicate types across modules
            let dedup_count = patch::remove_duplicate_types(&mut api_data);
            if dedup_count > 0 {
                println!("[dedup] Removed {} duplicate types", dedup_count);
            }

            let api_json = to_json_pretty_4space(&api_data)?;

            // Only write if content actually changed
            if api_json != original_content {
                fs::write(&api_path, api_json)?;
                println!("[save] Saved normalized api.json\n");
            } else {
                println!("[OK] api.json already normalized, no changes needed\n");
            }
            return Ok(());
        }
        ["dedup"] => {
            println!("[dedup] Note: dedup is now part of 'normalize'. Running normalize...\n");
            let original_content = fs::read_to_string(&api_path)?;
            let mut api_data = load_api_json(&api_path)?;

            let array_count = api::normalize_array_types(&mut api_data);
            let type_alias_count = api::normalize_type_aliases(&mut api_data);
            let enum_variant_count = api::normalize_enum_variant_types(&mut api_data);
            let dedup_count = patch::remove_duplicate_types(&mut api_data);

            if array_count > 0 {
                println!("[array] Normalized {} array type fields", array_count);
            }
            if type_alias_count > 0 {
                println!(
                    "[TYPE_ALIAS] Normalized {} type alias entries",
                    type_alias_count
                );
            }
            if enum_variant_count > 0 {
                println!(
                    "[ENUM_VARIANT] Normalized {} enum variant type entries",
                    enum_variant_count
                );
            }
            if dedup_count > 0 {
                println!("[dedup] Removed {} duplicate types", dedup_count);
            }

            let api_json = to_json_pretty_4space(&api_data)?;
            if api_json != original_content {
                fs::write(&api_path, api_json)?;
                println!("[save] Saved updated api.json\n");
            } else {
                println!("[OK] No changes needed\n");
            }
            return Ok(());
        }
        ["assemble-context", rest @ ..] => {
            // Fact-check + source-excerpt bundles for every SHIPPING guide
            // page, so the model that rewrites the prose needs no tools.
            let mut cfg = assemble_context::Config::new(project_root.clone(), &settings);
            for arg in rest {
                match *arg {
                    "--dry-run" => cfg.dry_run = true,
                    "--no-agent" => cfg.no_agent = true,
                    "--retry-failed" => cfg.retry_failed = true,
                    a if a.starts_with("--page=") => {
                        cfg.filter = Some(a.trim_start_matches("--page=").to_string());
                    }
                    a if a.starts_with("--agents=") => {
                        cfg.agents = a
                            .trim_start_matches("--agents=")
                            .parse()
                            .map_err(|_| anyhow::anyhow!("invalid {a}"))?;
                    }
                    a if a.starts_with("--model=") => {
                        cfg.model = Some(a.trim_start_matches("--model=").to_string());
                    }
                    a if a.starts_with("--timeout=") => {
                        let secs: u64 = a
                            .trim_start_matches("--timeout=")
                            .parse()
                            .map_err(|_| anyhow::anyhow!("invalid {a}"))?;
                        cfg.timeout = std::time::Duration::from_secs(secs);
                    }
                    a => anyhow::bail!("unknown assemble-context flag: {a}"),
                }
            }
            assemble_context::run(&cfg).map_err(|e| anyhow::anyhow!(e))?;
            return Ok(());
        }
        ["autofix"] | ["autofix", "run"] => {
            let output_dir = project_root.join("target").join("autofix");
            let api_data = load_api_json(&api_path)?;
            autofix::autofix_api(&api_data, &project_root, &output_dir, true)?;
            return Ok(());
        }
        ["check", "derives", ..] => {
            // The derive-parity gate. api.json's `derive` list per class is what
            // `IrBuilder::build_trait_functions` turns into real C-ABI exports;
            // this asks whether each of the ~40 emitted bindings then gives its
            // users a name for them. See doc/src/lint_derives.rs for the rule
            // it applies and the one judgement call it makes.
            let api_data = load_api_json(&api_path)?;
            let codegen_dir = project_root.join("target").join("codegen");
            let reports = lint_derives::check(&codegen_dir, &api_data)?;
            let (ok, table) = lint_derives::verdict(&reports);
            print!("{table}");
            // `--details [binding]` prints the per-derive breakdown and a
            // sample of concrete gaps. Read-only: it changes no verdict, it
            // only makes the numbers in the table above actionable without
            // having to make the gate fail on purpose to see them.
            if let Some(pos) = args.iter().position(|a| *a == "--details") {
                let only = args.get(pos + 1).filter(|a| !a.starts_with("--"));
                print!("{}", lint_derives::details(&reports, only.copied()));
            }
            if !ok {
                anyhow::bail!(
                    "azul-doc check derives failed: a declared derive is unreachable from a \
                     binding, or a recorded baseline is stale"
                );
            }
            return Ok(());
        }
        ["check", "links"] => {
            // The guide-pointer half of `check`, on its own. Fast (no api.json
            // scan): every `[text](page.md)`, `#anchor`, image and backticked
            // repo path under doc/guide/en must land on something real.
            let problems = lint_links::check_guide_links(&project_root);
            if !problems.is_empty() {
                eprintln!(
                    "[FAIL] dangling pointers in the guide ({}):",
                    problems.len()
                );
                for p in &problems {
                    eprintln!("    {}:{}: {}", p.file, p.line, p.detail);
                }
                anyhow::bail!("azul-doc check links failed: {} problem(s)", problems.len());
            }
            println!("[ok] every guide link, anchor and documented path resolves");
            return Ok(());
        }
        ["check"] | ["check", "layout"] => {
            // Fast, COMPILE-FREE layout / ABI-safety lint. Replaces the need to
            // compile the ~150k-line generated `memtest` crate just to guarantee
            // api.json stays in sync with the source repr(C) layout — which was
            // slow and OOM-prone. Pure analysis over the scanned worktree + api.json.
            let api_data = load_api_json(&api_path)?;
            let (diff, index, _warnings) =
                autofix::diff::analyze_api_diff(&project_root, &api_data, false)?;
            let mut problems = 0usize;

            // Lint 1: api.json <-> source layout desync. repr(C) layout is
            // field-ORDER-sensitive, so any modification here (field reorder /
            // type change / add / remove) is a real ABI mismatch — the class of
            // bug that silently corrupts `transmute` between the FFI mirror and
            // the source type. The diff compares fields in declaration order.
            let sync = diff.modifications.len()
                + diff.additions.len()
                + diff.removals.len()
                + diff.path_fixes.len();
            if sync > 0 {
                eprintln!("[FAIL] api.json <-> source desync ({} type(s)):", sync);
                for m in &diff.modifications {
                    eprintln!("    field/layout changed: {}", m.type_name);
                }
                for a in &diff.additions {
                    eprintln!("    in source, missing from api.json: {}", a.type_name);
                }
                for r in &diff.removals {
                    eprintln!("    in api.json, missing from source: {}", r);
                }
                for p in &diff.path_fixes {
                    eprintln!("    path changed: {}", p.type_name);
                }
                problems += sync;
            } else {
                println!("[ok] api.json layout matches source (field order + types in sync)");
            }

            // Lint 2: drop-guard gaps. A struct that owns raw heap (a `*ptr` or
            // `Box` field) but has NO `run_destructor` / `destructor` guard field
            // double-frees when nested by value inside another FFI struct: the
            // codegen emits `impl Drop { AzX_delete(self) }` (= drop_in_place of
            // the real type, dropping every field once) AND Rust then runs field
            // drop-glue (dropping every FFI field again). Self-guarding types
            // (azul Vec/String via `destructor`, hand-written via `run_destructor`)
            // no-op the second drop; an unguarded raw-heap field double-frees.
            // This lint makes such a gap impossible to introduce accidentally.
            // Only types EXPOSED via api.json get the codegen `impl Drop {_delete}`
            // + by-value nesting, so only they can hit the double-drop. Build the
            // set of exposed source paths from api.json `external` entries.
            let mut exposed: std::collections::HashSet<&str> = std::collections::HashSet::new();
            for (_ver, vd) in &api_data.0 {
                for (_mod, md) in &vd.api {
                    for (_cls, cd) in &md.classes {
                        if let Some(ext) = &cd.external {
                            exposed.insert(ext.as_str());
                        }
                    }
                }
            }
            use autofix::{type_index::TypeDefKind, types::RefKind};

            // Lint 2: DOUBLE-DROP invariant (field-glue delegation; fixed
            // 2026-07-07 — replaces the old `run_destructor` drop-guard scheme).
            // The codegen emits a mirror `impl Drop { AzX_delete }` — which runs
            // `drop_in_place::<RealX>` AND THEN Rust field-glue on the SAME bytes —
            // ONLY for TRUE LEAVES: a type with a custom `Drop` OR an owned raw
            // pointer (a Vec buffer / `*mut c_void` box; see
            // `struct_needs_own_drop` in doc/src/codegen/v2/lang_rust.rs). Plain
            // AGGREGATES (no custom `Drop`, no raw pointer) MUST get NO mirror
            // `Drop`: their field-glue frees each field exactly once via that
            // field's own `Drop`, which is what avoids the codegen double-drop that
            // SIGSEGV'd AppConfig/pyclass teardown. We verify the GENERATED mirror
            // against that classification — a pure aggregate that has an `impl Drop`
            // means the double-drop is back. Runs after `codegen all`; the check is
            // skipped (noted) if the generated file is absent.
            let gen_impl_drop: Option<std::collections::HashSet<String>> =
                std::fs::read_to_string(project_root.join("target/codegen/dll_api_internal.rs"))
                    .ok()
                    .map(|gen| {
                        gen.lines()
                            .filter_map(|l| l.trim_start().strip_prefix("impl Drop for Az"))
                            .map(|rest| {
                                rest.chars()
                                    .take_while(|c| c.is_alphanumeric() || *c == '_')
                                    .collect::<String>()
                            })
                            .filter(|s| !s.is_empty())
                            .collect()
                    });

            let mut dd_violations: Vec<(String, String)> = Vec::new();
            let mut non_repr_c: Vec<(String, String)> = Vec::new();
            let mut names: Vec<_> = index.iter_all().collect();
            names.sort_by_key(|(n, _)| *n);
            for (name, defs) in names {
                for def in defs {
                    if !exposed.contains(def.full_path.as_str()) {
                        continue; // internal / external-C-binding type: not codegen-dropped
                    }
                    if let TypeDefKind::Struct {
                        fields,
                        is_tuple_struct,
                        custom_impls,
                        repr,
                        ..
                    } = &def.kind
                    {
                        // Lint 3: an FFI-exposed struct MUST be `#[repr(C)]`. Default
                        // Rust struct layout is unspecified (fields may be reordered),
                        // so `transmute` between the FFI mirror and the source type is
                        // undefined behaviour / silent corruption.
                        if !repr.as_deref().is_some_and(|r| r.contains('C')) {
                            non_repr_c.push((name.clone(), def.full_path.clone()));
                        }
                        if *is_tuple_struct {
                            continue;
                        }
                        let has_custom_drop = custom_impls.iter().any(|s| s == "Drop");
                        let has_raw_ptr = fields
                            .values()
                            .any(|f| matches!(f.ref_kind, RefKind::ConstPtr | RefKind::MutPtr));
                        // A PURE AGGREGATE (no custom `Drop`, no owned raw pointer)
                        // must NOT carry a mirror `impl Drop` — it delegates to its
                        // fields' own `Drop` via Rust field-glue. If the generated
                        // mirror gives it one, the codegen double-drop is back.
                        if !has_custom_drop && !has_raw_ptr {
                            if let Some(dropset) = &gen_impl_drop {
                                if dropset.contains(name.as_str()) {
                                    dd_violations.push((name.clone(), def.full_path.clone()));
                                }
                            }
                        }
                    }
                }
            }
            match &gen_impl_drop {
                None => println!(
                    "[skip] double-drop invariant — target/codegen/dll_api_internal.rs absent \
                     (run `codegen all` first)"
                ),
                Some(_) if dd_violations.is_empty() => {
                    println!(
                        "[ok] double-drop invariant: no aggregate carries a mirror `impl Drop`"
                    )
                }
                Some(_) => {
                    eprintln!(
                        "[FAIL] {} aggregate type(s) got a mirror `impl Drop` — double-DROP \
                         regression. Mirror `Drop` must be leaves-only \
                         (doc/src/codegen/v2/lang_rust.rs `struct_needs_own_drop`):",
                        dd_violations.len()
                    );
                    for (n, p) in &dd_violations {
                        eprintln!("    {}  ({})", n, p);
                    }
                    problems += dd_violations.len();
                }
            }

            if !non_repr_c.is_empty() {
                eprintln!(
                    "[FAIL] {} FFI-exposed struct(s) are not `#[repr(C)]` (transmute UB):",
                    non_repr_c.len()
                );
                for (n, p) in &non_repr_c {
                    eprintln!("    {}  ({})", n, p);
                }
                problems += non_repr_c.len();
            } else {
                println!("[ok] all FFI-exposed structs are #[repr(C)]");
            }

            // Lint 4: examples may only name API symbols api.json still has.
            // Renaming a function renames the symbol in all ~38 bindings at
            // once, but examples and guide snippets are hand-written and
            // nothing regenerates them. Compiling them is the only other check
            // and it runs late, per-language, and skips any toolchain that
            // fails to install. See doc/src/lint_examples.rs.
            // Code that is correct, compiles, and is never reached. Three
            // bugs in one day had this shape — a font cache that was never
            // written, a map that never fetched a tile, a video that never
            // decoded — and no compiler warning is possible: `pub` silences
            // dead-code analysis and the binding that decides which function
            // ships is a STRING in api.json. See doc/src/lint_orphans.rs.
            let orphan_wiring = lint_orphans::orphaned_wiring_functions(&project_root);
            let orphan_fns = lint_orphans::unreferenced_public_fns(&project_root);
            if orphan_wiring.is_empty() && orphan_fns.is_empty() {
                println!("[ok] no orphaned wiring functions or unreferenced glue");
            } else {
                for o in orphan_wiring.iter().chain(orphan_fns.iter()) {
                    eprintln!("[FAIL] {}:{}: {} — {}", o.file, o.line, o.symbol, o.why);
                }
            }

            match lint_examples::run(&project_root, &api_data) {
                Err(why) => {
                    eprintln!("[FAIL] the examples lint could not run: {why}");
                    problems += 1;
                }
                Ok(stale) if stale.is_empty() => {
                    println!("[ok] examples reference no removed/renamed API symbols");
                }
                Ok(stale) => {
                    eprintln!(
                        "[FAIL] {} example call site(s) invoke a function api.json does not define:",
                        stale.len()
                    );
                    for f in &stale {
                        match &f.suggestion {
                            Some(s) => eprintln!(
                                "    {}:{}: {} — no such function `{}` (did you mean `{}`?)",
                                f.file, f.line, f.token, f.function, s
                            ),
                            None => eprintln!(
                                "    {}:{}: {} — no such function `{}`",
                                f.file, f.line, f.token, f.function
                            ),
                        }
                    }
                    problems += stale.len();
                }
            }

            // Lint 3: guide pointers. A `[text](../dom.md)` whose page moved,
            // an image that is not on disk, a `#anchor` with no heading behind
            // it, or a backticked `core/src/foo.rs` that was renamed — each is
            // a link the deployed site serves broken. Skipped under
            // `check layout`, which is the ABI-only subset.
            if args.get(2).is_none() {
                let dangling = lint_links::check_guide_links(&project_root);
                if dangling.is_empty() {
                    println!("[ok] every guide link, anchor and documented path resolves");
                } else {
                    eprintln!(
                        "[FAIL] dangling pointers in the guide ({}):",
                        dangling.len()
                    );
                    for p in &dangling {
                        eprintln!("    {}:{}: {}", p.file, p.line, p.detail);
                    }
                    problems += dangling.len();
                }
            }

            // Lint 5: DANGLING TYPE REFERENCES. Every type named by a field, an
            // enum payload, a function argument or a return must be a type
            // api.json actually defines.
            //
            // Nothing else catches this. Lint 1 compares api.json against the
            // SOURCE, and a source type spelled through a local `use ... as`
            // alias matches itself perfectly: `InputSample.timestamp` was
            // recorded as `CoreInstant` - this module's alias for
            // `azul_core::task::Instant` - and every check stayed green while
            // the codegen was set to emit a field of type `AzCoreInstant`,
            // which is declared nowhere. The failure would have surfaced as a
            // C compile error in whichever binding a user built first, with
            // nothing pointing back at the alias.
            //
            // The referenced set already excludes primitives and single-letter
            // generic parameters, so what is left is names that should resolve
            // to a class and do not.
            {
                let (referenced, chains) =
                    api::collect_all_referenced_types_from_api_with_chains(&api_data);
                let mut defined: std::collections::HashSet<&str> = std::collections::HashSet::new();
                // `classes` is the whole namespace - callback typedefs live
                // there too, as classes carrying a `callback_typedef`.
                for (_ver, vd) in &api_data.0 {
                    for (_mod, md) in &vd.api {
                        for cls in md.classes.keys() {
                            defined.insert(cls.as_str());
                        }
                    }
                }
                let dangling: Vec<&String> = referenced
                    .iter()
                    .filter(|t| !defined.contains(t.as_str()))
                    .collect();
                if dangling.is_empty() {
                    println!("[ok] every type api.json references is a type api.json defines");
                } else {
                    eprintln!(
                        "[FAIL] api.json references {} type(s) it does not define:",
                        dangling.len()
                    );
                    for t in &dangling {
                        match chains.get(*t) {
                            Some(chain) => eprintln!(
                                "    `{}` (first seen at {}) - if this is a local `use ... as` \
                                 alias, spell the real type in the source field",
                                t, chain
                            ),
                            None => eprintln!("    `{}`", t),
                        }
                    }
                    problems += dangling.len();
                }
            }

            // Lint 6: the text of the app pages. api.json holds a card, a description,
            // docs and a changelog for each app of scripts/demo_apps.toml. An app with no
            // text, text for an app that is not listed, a front page card without its words,
            // and lines against the wording guide are all errors. See
            // doc/src/docgen/app_copy.rs. Skipped under `check layout`.
            if args.get(2).is_none() {
                let latest = api_data.get_latest_version_str().unwrap_or_default().to_string();
                let copy = api_data
                    .get_version(&latest)
                    .map(|v| v.apps.clone())
                    .unwrap_or_default();
                let found = docgen::app_copy::problems(
                    &copy,
                    &dllgen::demo_apps::Manifest::embedded(),
                    &docgen::site_map::SiteMap::embedded(),
                );
                if found.is_empty() {
                    println!("[ok] the text of the app pages is complete and follows the wording guide");
                } else {
                    eprintln!("[FAIL] the text of the app pages in api.json ({}):", found.len());
                    for p in &found {
                        eprintln!("    {p}");
                    }
                    problems += found.len();
                }
            }

            // Lint 7: the pictures of the generated site. Every <img> has a width and a
            // height (or sits in a box with an aspect ratio), so that nothing shifts when a
            // picture loads. It looks at the site that `azul-doc deploy` wrote and is
            // skipped when there is none. See doc/src/docgen/img_dims.rs.
            if args.get(2).is_none() {
                let site = project_root.join("doc").join("target").join("deploy");
                if site.is_dir() {
                    let found = docgen::img_dims::verify_tree(&site);
                    if found.is_empty() {
                        println!("[ok] every picture of the generated site has a size");
                    } else {
                        eprintln!("[FAIL] pictures without a size in the generated site ({}):", found.len());
                        for p in found.iter().take(40) {
                            eprintln!("    {p}");
                        }
                        problems += found.len();
                    }
                }
            }

            // Lint 8: the lock on the owner's wording (scripts/docs_lock.py). The guide, the blog, the /ui page text, the
            // release notes and the release page text are the owner's: a changed word fails the check, with the rule and the name
            // of the file. Skipped under `check layout`. The authoritative value is a repository secret that CI compares; this
            // is the local check against doc/DOCS_LOCK.toml.
            if args.get(2).is_none() {
                let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .parent()
                    .unwrap_or(std::path::Path::new("."));
                match std::process::Command::new("python3")
                    .arg("scripts/docs_lock.py")
                    .arg("check")
                    .current_dir(root)
                    .output()
                {
                    Ok(out) if out.status.success() => {
                        println!("[ok] {}", String::from_utf8_lossy(&out.stdout).trim());
                    }
                    Ok(out) => {
                        eprintln!("[FAIL] the owner's wording changed:");
                        eprint!("{}", String::from_utf8_lossy(&out.stderr));
                        problems += 1;
                    }
                    Err(e) => {
                        eprintln!("[FAIL] the docs lock cannot run (scripts/docs_lock.py needs python3): {e}");
                        problems += 1;
                    }
                }
            }

            if problems > 0 {
                anyhow::bail!("azul-doc check failed: {} problem(s)", problems);
            }
            println!("\nazul-doc check: passed");
            return Ok(());
        }
        ["autotest", rest @ ..] => {
            // Adversarial-test-generation harness: enumerate + categorize functions,
            // emit per-function strategies + a subagent task manifest.
            // Usage: autotest [--crate <name>] [--file <relpath>] [--out <dir>]
            let opts = autotest::AutotestOptions::parse(rest)?;
            autotest::run(&project_root, &opts)?;
            return Ok(());
        }
        ["doc-coverage", rest @ ..] => {
            // API documentation-completeness harness: find undocumented public
            // items in api.json, map to source, split into N balanced per-agent
            // task files. Usage: doc-coverage [--agents <N>] [--out <dir>]
            let opts = doc_coverage::DocCoverageOptions::parse(rest)?;
            let api_data = load_api_json(&api_path)?;
            doc_coverage::run(&project_root, &api_data, &opts)?;
            return Ok(());
        }
        ["e2e", rest @ ..] => {
            // RUN e2e JSON scenarios headlessly, in ONE process, printing a
            // cargo-test-style report. The in-process equivalent of
            // `AZ_E2E=<path> ./app`, but with no host binary to link and no
            // process-per-file bash loop (the corpus is ~13k files).
            // Usage: e2e <file-or-dir.json> [--filter <substr>] [--list] [--jobs <n>]
            //            [--keep-going]
            //
            // `--keep-going`: a red step does not end its scenario; the report
            // lists EVERY red step (default: the first red step ends it).
            //
            // Run from the PROJECT ROOT, not doc/ (main() chdir'd to the manifest
            // dir above). Scenario files use repo-root-relative paths — e.g.
            // `capture_damage_png` writes `target/e2e/<name>.png` — exactly as the
            // DLL host does when CI runs them from the root. Staying in doc/ would
            // silently write into doc/target/ (or fail with ENOENT).
            std::env::set_current_dir(&project_root)
                .with_context(|| format!("cannot enter project root {}", project_root.display()))?;
            let opts = e2erun::E2eRunOptions::parse(rest)?;
            let code = e2erun::run(&opts, &settings.layout)?;
            std::process::exit(code);
        }
        ["gen-e2e", rest @ ..] => {
            // Fan out a fleet of cheap Claude agents that turn each ONE-LINE test
            // description in <txt> into a real e2e JSON test in <out-dir>.
            // GENERATES tests only — running them is a separate step.
            // Incremental + content-addressed: re-running never regenerates a
            // line whose artifact is present and valid, whatever the corpus did.
            // Usage: gen-e2e <txt> <out-dir> [--jobs N] [--model M] [--effort E]
            //                [--claude-api-key <key>] [--limit N] [--filter <tag>]
            //                [--dry-run] [--redo] [--prune]
            //                [--review-batch N [--review-model M] [--review-effort E]]
            //
            // `--review-batch N` is the slow lane: generate N, RUN exactly those
            // N in-process, have ONE agent review the batch against the corpus
            // lines and the current prompt, write `<out-dir>/_review-<id>.md`,
            // and STOP. The operator then edits `build_prompt` in gene2e.rs and
            // REBUILDS — a deliberate gate, so a prompt change is a reviewed,
            // committed act rather than a runtime side effect.
            let mut opts = gene2e::GenE2eOptions::parse(rest)?;
            // The scenarios it runs (`--review-batch`) run under the engine's settings the tool read
            // from its environment at its start.
            opts.layout = settings.layout.clone();
            gene2e::run(&project_root, &opts)?;
            return Ok(());
        }
        ["discover"] => {
            // Discover all public functions in the workspace index
            // Prints one line per function: TypeName.method_name
            let index = autofix::type_index::TypeIndex::build(&project_root, false)?;

            let mut all_types: Vec<_> = index.iter_all().collect();
            all_types.sort_by_key(|(name, _)| *name);

            for (type_name, type_defs) in all_types {
                for type_def in type_defs {
                    for method in &type_def.methods {
                        if method.is_public {
                            println!("{}.{} {}", type_name, method.name, method.signature());
                        }
                    }
                }
            }
            return Ok(());
        }
        ["discover", pattern] => {
            // Discover functions matching a pattern (e.g., "Dom" or "Callback")
            let index = autofix::type_index::TypeIndex::build(&project_root, false)?;

            let pattern_lower = pattern.to_lowercase();
            let mut all_types: Vec<_> = index
                .iter_all()
                .filter(|(name, _)| name.to_lowercase().contains(&pattern_lower))
                .collect();
            all_types.sort_by_key(|(name, _)| *name);

            if all_types.is_empty() {
                println!("No types found matching '{}'", pattern);
                return Ok(());
            }

            for (type_name, type_defs) in all_types {
                for type_def in type_defs {
                    for method in &type_def.methods {
                        if method.is_public {
                            println!("{}.{} {}", type_name, method.name, method.signature());
                        }
                    }
                }
            }
            return Ok(());
        }
        ["autofix", "debug", "type", type_name] => {
            // Debug a specific type in the workspace index
            let index = autofix::type_index::TypeIndex::build(&project_root, true)?;
            autofix::debug::debug_type_in_index(&index, type_name);
            return Ok(());
        }
        ["autofix", "debug", "chain", type_name] => {
            // Debug type resolution chain
            let index = autofix::type_index::TypeIndex::build(&project_root, true)?;
            autofix::debug::debug_resolve_type_chain(&index, type_name);
            return Ok(());
        }
        ["autofix", "debug", "api", type_name] => {
            // Debug a specific type from api.json against workspace
            let api_data = load_api_json(&api_path)?;
            let index = autofix::type_index::TypeIndex::build(&project_root, true)?;
            autofix::debug::debug_api_type(&index, &api_data, type_name);
            return Ok(());
        }
        ["autofix", "debug", "file", file_path] => {
            // Debug parsing a specific file
            autofix::debug::debug_parse_file(std::path::Path::new(file_path))?;
            return Ok(());
        }
        ["autofix", "debug", "difficult"] | ["autofix", "difficult"] => {
            // Analyze and rank types by FFI difficulty
            let api_data = load_api_json(&api_path)?;
            autofix::debug::analyze_ffi_difficulty(&api_data);
            return Ok(());
        }
        ["autofix", "debug", "internal"] | ["autofix", "internal"] => {
            // Show types that should be internal-only
            let api_data = load_api_json(&api_path)?;
            autofix::debug::show_internal_only_types(&api_data);
            return Ok(());
        }
        ["autofix", "difficult", "remove", items @ ..] if !items.is_empty() => {
            // Remove multiple functions/types from api.json
            // Usage: autofix difficult remove ImageRef.get_data ImageRef.into_inner DecodedImage

            // Clear the patches folder to avoid stale patches
            let patches_dir = project_root.join("target").join("autofix").join("patches");
            if patches_dir.exists() {
                let _ = fs::remove_dir_all(&patches_dir);
            }
            fs::create_dir_all(&patches_dir)?;

            let api_data = load_api_json(&api_path)?;

            // Get the latest version
            let version = api_data
                .get_latest_version_str()
                .ok_or_else(|| anyhow::anyhow!("No versions in api.json"))?
                .to_string();

            let version_data = api_data
                .get_version(&version)
                .ok_or_else(|| anyhow::anyhow!("Version not found"))?;

            println!(
                "[remove] Generating patches to remove {} items...\n",
                items.len()
            );

            let mut patch_count = 0;

            for item in items {
                match autofix::function_diff::parse_remove_spec(item, version_data) {
                    Ok(target) => {
                        println!("  - {}", target.describe());
                        let patch = target.patch(&version);
                        let patch_path = patches_dir.join(target.file_name());
                        let json = serde_json::to_string_pretty(&patch)?;
                        fs::write(&patch_path, &json)?;
                        patch_count += 1;
                    }
                    Err(e) => eprintln!("  [WARN] {}", e),
                }
            }

            if patch_count > 0 {
                println!(
                    "\n[OK] {} patches written to: {}",
                    patch_count,
                    patches_dir.display()
                );
                println!(
                    "\n\x1b[1;33mIMPORTANT\x1b[0m: Apply patches immediately or they may become \
                     stale:"
                );
                println!(
                    "  cargo run --bin azul-doc -- autofix apply {}",
                    patches_dir.display()
                );
                println!("\nTo preview changes without applying:");
                println!("  cargo run --bin azul-doc -- autofix explain");
            } else {
                println!("\n[WARN] No patches generated - items not found in api.json");
            }

            return Ok(());
        }
        ["autofix", "debug", "modules"] | ["autofix", "modules"] => {
            // Show types in wrong modules
            let api_data = load_api_json(&api_path)?;
            autofix::debug::show_wrong_module_types(&api_data);
            return Ok(());
        }
        ["autofix", "debug", "deps"] | ["autofix", "deps"] => {
            // Analyze function dependencies on difficult/internal types
            let api_data = load_api_json(&api_path)?;
            autofix::debug::analyze_function_dependencies(&api_data);
            return Ok(());
        }
        ["autofix", "explain"] => {
            let patches_dir = project_root.join("target").join("autofix").join("patches");

            if !patches_dir.exists() {
                eprintln!("No patches found. Run 'azul-doc autofix' first.");
                std::process::exit(1);
            }

            patch::explain_patches(&patches_dir)?;
            return Ok(());
        }
        // function management commands
        ["autofix", "list", type_spec] => {
            // List functions for a type: autofix list Dom
            // Or with module prefix: autofix list dom.Dom
            let api_data = load_api_json(&api_path)?;
            let index = autofix::type_index::TypeIndex::build(&project_root, false)?;

            // Get the latest version
            let version = api_data
                .get_latest_version_str()
                .ok_or_else(|| anyhow::anyhow!("No versions in api.json"))?;

            // Parse type_spec: could be "TypeName" or "module.TypeName"
            let type_name = if type_spec.contains('.') {
                type_spec.rsplit('.').next().unwrap_or(type_spec)
            } else {
                type_spec
            };

            match autofix::function_diff::list_type_functions(type_name, &index, &api_data, version)
            {
                Ok(result) => {
                    println!("\n=== Functions for {} ===\n", result.type_name);

                    if !result.source_only.is_empty() {
                        println!(
                            "[ INFO ] In source only ({} - need to add to api.json):",
                            result.source_only.len()
                        );
                        for name in &result.source_only {
                            println!("  + {}", name);
                        }
                        println!();
                    }

                    if !result.api_only.is_empty() {
                        println!(
                            "[ INFO ] In api.json only ({} - may be stale):",
                            result.api_only.len()
                        );
                        for name in &result.api_only {
                            println!("  - {}", name);
                        }
                        println!();
                    }

                    if !result.both.is_empty() {
                        println!("✓ In both ({}):", result.both.len());
                        for name in &result.both {
                            println!("  = {}", name);
                        }
                        println!();
                    }

                    if !result.differences.is_empty() {
                        println!(
                            "[ WARN ] Signature differs from the source ({}):",
                            result.differences.len()
                        );
                        for d in &result.differences {
                            println!("  ~ {}", d.name);
                            for line in &d.differences {
                                println!("      {}", line);
                            }
                        }
                        println!();
                    }

                    println!(
                        "Summary: {} source-only, {} api-only, {} matching, {} differing",
                        result.source_only.len(),
                        result.api_only.len(),
                        result.both.len(),
                        result.differences.len()
                    );
                }
                Err(e) => {
                    eprintln!("Error: {}", e);
                    std::process::exit(1);
                }
            }
            return Ok(());
        }
        ["autofix", "add", fn_spec, "--fn", free_fn_path] => {
            // A function whose body calls a FREE function:
            // autofix add RawImage.from_text --fn azul_layout::cpurender::text_image
            let patches_dir = pending_patches_dir(&project_root, "ADD")?;
            let api_data = load_api_json(&api_path)?;
            let version = api_data
                .get_latest_version_str()
                .ok_or_else(|| anyhow::anyhow!("No versions in api.json"))?
                .to_string();
            let version_data = api_data
                .get_version(&version)
                .ok_or_else(|| anyhow::anyhow!("Version not found"))?;
            match autofix::add::free_fn_patch_file(
                &project_root,
                fn_spec,
                free_fn_path,
                version_data,
                &version,
            ) {
                Ok((file, patch, free_fn)) => {
                    println!(
                        "[ADD] {} calls {} (defined in {}): {}",
                        fn_spec,
                        free_fn.path,
                        free_fn.defined_in,
                        free_fn.method.signature()
                    );
                    autofix::add::write_patch_files(&patches_dir, std::slice::from_ref(&file))?;
                    let class_name = fn_spec.rsplit('.').nth(1).unwrap_or_default();
                    // a pending removal of the whole class: remove, then add = replace
                    autofix::pending::prepare_add(&patches_dir, class_name, version_data)?;
                    let superseded =
                        autofix::pending::supersede_pending_removals(&patches_dir, class_name, &patch)?;
                    if !superseded.is_empty() {
                        println!(
                            "[ADD] Supersedes the pending removal of {}: {}",
                            class_name,
                            superseded.join(", ")
                        );
                    }
                    println!("\n[OK] Patch written to: {}", patches_dir.join(&file.name).display());
                    println!("  cargo run --bin azul-doc -- autofix apply {}", patches_dir.display());
                }
                Err(e) => {
                    eprintln!("Error: {}", e);
                    std::process::exit(1);
                }
            }
            return Ok(());
        }
        ["autofix", "add", fn_specs @ ..] if !fn_specs.is_empty() && !fn_specs.contains(&"--fn") => {
            // Add function(s) to api.json: autofix add Dom.add_callback
            // Or with wildcard: autofix add Dom.*
            // Several at once (one index build): autofix add Dom.a Dom.b T.*
            // Also automatically adds the type if it's not in api.json yet

            let patches_dir = pending_patches_dir(&project_root, "ADD")?;

            let api_data = load_api_json(&api_path)?;
            let index = autofix::type_index::TypeIndex::build(&project_root, false)?;

            // Get the latest version
            let version = api_data
                .get_latest_version_str()
                .ok_or_else(|| anyhow::anyhow!("No versions in api.json"))?
                .to_string();

            for &fn_spec in fn_specs {
                // Parse fn_spec: "TypeName.method" or "TypeName.*" or "module.TypeName.method"
                let parts: Vec<&str> = fn_spec.split('.').collect();

                if parts.len() < 2 {
                    eprintln!(
                        "Error: Invalid format. Use: TypeName.method or TypeName.* or \
                         module.TypeName.method"
                    );
                    std::process::exit(1);
                }

                let (type_name, method_spec) = if parts.len() == 2 {
                    (parts[0], parts[1])
                } else {
                    // module.TypeName.method - ignore the module prefix, we'll determine it
                    // automatically
                    (parts[parts.len() - 2], parts[parts.len() - 1])
                };

                // Find the type in source: api.json names some types without the
                // Az prefix their Rust definition carries (String is AzString)
                let type_def = match index
                    .resolve(type_name, None)
                    .or_else(|| index.resolve(&format!("Az{type_name}"), None))
                {
                    Some(t) => t,
                    None => {
                        eprintln!("Error: Type '{}' not found in source code", type_name);
                        std::process::exit(1);
                    }
                };

                // Find which module the type is in (from api.json), or determine automatically
                let version_data = api_data
                    .get_version(&version)
                    .ok_or_else(|| anyhow::anyhow!("Version not found"))?;

                let type_exists = autofix::function_diff::type_exists_in_api(type_name, version_data);

                if !type_exists {
                    // Type doesn't exist in api.json - use the new function to add it with dependencies
                    println!(
                        "[ADD] Type '{}' not found in api.json, adding with transitive \
                         dependencies...\n",
                        type_name
                    );

                    match autofix::add::new_type_patch_files(
                        type_name,
                        method_spec,
                        &index,
                        version_data,
                        &version,
                    ) {
                        Ok((files, result)) => {
                            // Show what will be added
                            println!("Types to add:");
                            for (ty, module) in &result.added_types {
                                println!("  + {} (-> {} module)", ty, module);
                            }

                            if !result.skipped_types.is_empty() {
                                println!("\nTypes already in api.json (skipped):");
                                for ty in &result.skipped_types {
                                    println!("  - {}", ty);
                                }
                            }

                            if !result.missing_types.is_empty() {
                                println!("\n[WARN] Types not found in workspace:");
                                for ty in &result.missing_types {
                                    println!("  ? {}", ty);
                                }
                            }

                            if !result.added_methods.is_empty() {
                                println!("\nMethods to add to {}:", type_name);
                                for m in &result.added_methods {
                                    println!("  + {}", m);
                                }
                            }

                            autofix::add::write_patch_files(&patches_dir, &files)?;
                            for file in &files {
                                println!("  [file] {}", file.name);
                            }

                            println!(
                                "\n[OK] {} patches written to: {}",
                                files.len(),
                                patches_dir.display()
                            );
                            println!(
                                "\n\x1b[1;33mIMPORTANT\x1b[0m: Apply patches immediately or they may \
                                 become stale:"
                            );
                            println!(
                                "  cargo run --bin azul-doc -- autofix apply {}",
                                patches_dir.display()
                            );
                            println!("\nTo preview changes without applying:");
                            println!("  cargo run --bin azul-doc -- autofix explain");
                        }
                        Err(e) => {
                            eprintln!("Error generating patches: {}", e);
                            std::process::exit(1);
                        }
                    }

                    continue;
                }

                // Type exists - just add the functions (original behavior)
                let module_name = autofix::function_diff::find_type_module(type_name, version_data)
                    .unwrap()
                    .to_string();

                // api.json as the pending patches will leave it: an entry a pending
                // `autofix remove` drops can be re-added (a changed signature) in
                // the same round; a pending removal of the whole class becomes a
                // removal of its entries (remove, then add = replace)
                let pending =
                    autofix::pending::prepare_add(&patches_dir, type_name, version_data)?;
                if pending.class {
                    eprintln!(
                        "Error: a pending patch in {} removes the class '{}'; run `autofix apply` \
                         first, then add",
                        patches_dir.display(),
                        type_name
                    );
                    std::process::exit(1);
                }
                let api_class = autofix::function_diff::find_api_class(type_name, version_data)
                    .map(|class| pending.apply_to(class));

                // Get matching methods
                let all: Vec<_> = type_def.methods.iter().collect();
                let methods = autofix::function_diff::api_candidate_methods(
                    type_name,
                    &all,
                    method_spec,
                    api_class.as_ref(),
                    &|t: &str| autofix::function_diff::ffi_carries(t, version_data, &index),
                );

                if methods.is_empty() {
                    println!(
                        "No matching public methods found for '{}.{}'",
                        type_name, method_spec
                    );
                    continue;
                }

                println!(
                    "[ADD] Generating patch to add {} function(s) to {}\n",
                    methods.len(),
                    type_name
                );

                // Show what will be added
                for m in &methods {
                    let ctor_str = if m.is_constructor {
                        " [constructor]"
                    } else {
                        ""
                    };
                    println!("  + fn {}{}{}", m.name, m.signature(), ctor_str);
                }

                // Generate the patch
                let patch = autofix::function_diff::generate_add_functions_patch(
                    type_name,
                    &methods,
                    &module_name,
                    &version,
                    type_def,
                );

                // Write patch to file
                let patch_path = patches_dir
                    .join(autofix::add::functions_patch_file_name(type_name, method_spec));

                let json = serde_json::to_string_pretty(&patch)?;
                fs::write(&patch_path, &json)?;

                // The re-added entries supersede their pending removals, whatever
                // order `autofix apply` takes the patches in
                let superseded =
                    autofix::pending::supersede_pending_removals(&patches_dir, type_name, &patch)?;
                if !superseded.is_empty() {
                    println!(
                        "[ADD] Supersedes the pending removal of {}: {}",
                        type_name,
                        superseded.join(", ")
                    );
                }

                println!("\n[OK] Patch written to: {}", patch_path.display());
                println!(
                    "\n\x1b[1;33mIMPORTANT\x1b[0m: Apply patches immediately or they may become stale:"
                );
                println!(
                    "  cargo run --bin azul-doc -- autofix apply {}",
                    patches_dir.display()
                );
                println!("\nTo preview changes without applying:");
                println!("  cargo run --bin azul-doc -- autofix explain");
            }

            return Ok(());
        }
        ["autofix", "remove", fn_spec] => {
            // Remove a function or a whole class from api.json:
            // autofix remove Dom.some_function / autofix remove widgets.Foo
            let patches_dir = pending_patches_dir(&project_root, "REMOVE")?;

            let api_data = load_api_json(&api_path)?;

            // Get the latest version
            let version = api_data
                .get_latest_version_str()
                .ok_or_else(|| anyhow::anyhow!("No versions in api.json"))?
                .to_string();

            // `module.Type.fn`, `Type.fn`, `module.Type` (a whole class), `Type`
            let version_data = api_data
                .get_version(&version)
                .ok_or_else(|| anyhow::anyhow!("Version not found"))?;
            let target = autofix::function_diff::parse_remove_spec(fn_spec, version_data)
                .map_err(|e| {
                    anyhow::anyhow!(
                        "{e}. Use: module.TypeName.method, TypeName.method, module.TypeName or \
                         TypeName"
                    )
                })?;

            println!("[remove] Generating patch to remove {}\n", target.describe());

            let patch = target.patch(&version);
            let patch_path = patches_dir.join(target.file_name());

            let json = serde_json::to_string_pretty(&patch)?;
            fs::write(&patch_path, &json)?;

            println!("[OK] Patch written to: {}", patch_path.display());
            println!(
                "\n\x1b[1;33mIMPORTANT\x1b[0m: Apply patches immediately or they may become stale:"
            );
            println!(
                "  cargo run --bin azul-doc -- autofix apply {}",
                patches_dir.display()
            );
            println!("\nTo preview changes without applying:");
            println!("  cargo run --bin azul-doc -- autofix explain");

            return Ok(());
        }
        ["unused"] | ["unused", ..] => {
            println!("The 'unused' command has been removed.");
            println!("Use 'autofix' instead — it includes reachability analysis.");
            std::process::exit(1);
        }
        ["autofix", "apply", "safe", patch_dir] | ["patch", "safe", patch_dir] => {
            println!("[FIX] Applying safe (path-only) patches to api.json...\n");

            // Load API data (need mutable copy for patching)
            let api_json_str = fs::read_to_string(&api_path)
                .with_context(|| format!("Failed to read api.json from {}", api_path.display()))?;
            let mut api_data =
                api::ApiData::from_str(&api_json_str).context("Failed to parse API definition")?;

            // Get project root (parent of doc/) for resolving paths
            let patch_path = PathBuf::from(&args[3]);
            let patch_path = if patch_path.is_absolute() {
                patch_path
            } else {
                // Try relative to project root first
                let project_relative = project_root.join(&patch_path);
                if project_relative.exists() {
                    project_relative
                } else {
                    // Fall back to current dir (doc/)
                    patch_path
                }
            };

            if !patch_path.is_dir() {
                anyhow::bail!("Path must be a directory: {}", patch_path.display());
            }

            // Apply only path-only patches and delete them
            let stats = patch::apply_path_only_patches(&mut api_data, &patch_path)?;

            if stats.successful > 0 {
                // Normalize class names where external path differs from API name
                match patch::normalize_class_names(&mut api_data) {
                    Ok(count) if count > 0 => {
                        println!("\n[OK] Renamed {} classes to match external paths", count);
                    }
                    Ok(_) => {}
                    Err(e) => {
                        eprintln!("[WARN]  Warning: Failed to normalize class names: {}", e);
                    }
                }

                // Save updated api.json
                let api_json = to_json_pretty_4space(&api_data)?;
                fs::write(&api_path, api_json)?;
                println!("\n[save] Saved updated api.json");
            }

            if stats.failed > 0 {
                std::process::exit(1);
            }

            return Ok(());
        }
        ["autofix", "apply"] => {
            // Default to target/autofix/patches - intelligently discover it
            let patches_dir = find_patches_dir(&project_root)?;

            println!("[FIX] Applying patches from {}...\n", patches_dir.display());

            // Load API data (need mutable copy for patching)
            let api_json_str = fs::read_to_string(&api_path)
                .with_context(|| format!("Failed to read api.json from {}", api_path.display()))?;
            let mut api_data =
                api::ApiData::from_str(&api_json_str).context("Failed to parse API definition")?;

            // Apply all patches from directory
            let stats = patch::apply_patches_from_directory(&mut api_data, &patches_dir)?;

            stats.print_summary();

            if stats.successful > 0 || stats.total_changes > 0 {
                // Normalize class names where external path differs from API name
                match patch::normalize_class_names(&mut api_data) {
                    Ok(count) if count > 0 => {
                        println!("[OK] Renamed {} classes to match external paths", count);
                    }
                    Ok(_) => {}
                    Err(e) => {
                        eprintln!("[WARN]  Warning: Failed to normalize class names: {}", e);
                    }
                }
            }

            // Always normalize Az prefixes (even if no patches applied)
            let az_renamed = patch::normalize_az_prefixes(&mut api_data);
            if az_renamed > 0 {
                println!("[FIX] Renamed {} types to remove Az prefix", az_renamed);
            }

            // Save updated api.json if any changes
            if stats.successful > 0 || stats.total_changes > 0 || az_renamed > 0 {
                let api_json = to_json_pretty_4space(&api_data)?;
                fs::write(&api_path, api_json)?;
                println!("\n[save] Saved updated api.json");
            }

            // Remove empty modules after patching
            let api_json_str = fs::read_to_string(&api_path)?;
            let mut fresh_api_data = api::ApiData::from_str(&api_json_str)?;
            let empty_modules_removed = api::remove_empty_modules(&mut fresh_api_data);

            if empty_modules_removed > 0 {
                println!("[OK] Removed {} empty modules", empty_modules_removed);
                let api_json = to_json_pretty_4space(&fresh_api_data)?;
                fs::write(&api_path, api_json)?;
                println!("\n[save] Saved updated api.json");
            }

            if stats.has_errors() {
                std::process::exit(1);
            }

            return Ok(());
        }
        ["autofix", "apply", patch_file] | ["patch", patch_file] => {
            println!("[FIX] Applying patches to api.json...\n");

            // Load API data (need mutable copy for patching)
            let api_json_str = fs::read_to_string(&api_path)
                .with_context(|| format!("Failed to read api.json from {}", api_path.display()))?;
            let mut api_data =
                api::ApiData::from_str(&api_json_str).context("Failed to parse API definition")?;

            // Get project root (parent of doc/) for resolving paths
            let patch_path = PathBuf::from(patch_file);
            let patch_path = if patch_path.is_absolute() {
                patch_path
            } else {
                // Try relative to project root first
                let project_relative = project_root.join(&patch_path);
                if project_relative.exists() {
                    project_relative
                } else {
                    // Fall back to current dir (doc/)
                    patch_path
                }
            };

            // Check if it's a directory or file
            if patch_path.is_dir() {
                // Apply all patches from directory
                let stats = patch::apply_patches_from_directory(&mut api_data, &patch_path)?;

                stats.print_summary();

                if stats.successful > 0 || stats.total_changes > 0 {
                    // Normalize class names where external path differs from API name
                    match patch::normalize_class_names(&mut api_data) {
                        Ok(count) if count > 0 => {
                            println!("[OK] Renamed {} classes to match external paths", count);
                        }
                        Ok(_) => {}
                        Err(e) => {
                            eprintln!("[WARN]  Warning: Failed to normalize class names: {}", e);
                        }
                    }
                }

                // Always normalize Az prefixes (even if no patches applied)
                let az_renamed = patch::normalize_az_prefixes(&mut api_data);
                if az_renamed > 0 {
                    println!("[FIX] Renamed {} types to remove Az prefix", az_renamed);
                }

                // Save updated api.json if any changes
                if stats.successful > 0 || stats.total_changes > 0 || az_renamed > 0 {
                    let api_json = to_json_pretty_4space(&api_data)?;
                    fs::write(&api_path, api_json)?;
                    println!("\n[save] Saved updated api.json");
                }

                // NOTE: We do NOT remove unused types after autofix patches.
                // autofix adds types that are transitively reachable from functions
                // in the workspace index, but find_unused_types may not see them as
                // reachable because the api.json type definitions may be incomplete.

                // Remove empty modules after patching
                let api_json_str = fs::read_to_string(&api_path)?;
                let mut fresh_api_data = api::ApiData::from_str(&api_json_str)?;
                let empty_modules_removed = api::remove_empty_modules(&mut fresh_api_data);

                if empty_modules_removed > 0 {
                    println!("[OK] Removed {} empty modules", empty_modules_removed);
                    let api_json = to_json_pretty_4space(&fresh_api_data)?;
                    fs::write(&api_path, api_json)?;
                    println!("\n[save] Saved updated api.json");
                }

                if stats.has_errors() {
                    std::process::exit(1);
                }
            } else {
                // Apply single patch file
                let patch = patch::ApiPatch::from_file(&patch_path).with_context(|| {
                    format!("Failed to load patch file: {}", patch_path.display())
                })?;

                match patch.apply(&mut api_data) {
                    Ok((count, errors)) => {
                        if errors.is_empty() {
                            println!("[OK] Applied {} changes\n", count);
                        } else {
                            println!(
                                "[WARN]  Applied {} changes with {} errors\n",
                                count,
                                errors.len()
                            );
                        }

                        // Normalize class names where external path differs from API name
                        match patch::normalize_class_names(&mut api_data) {
                            Ok(count) if count > 0 => {
                                println!(
                                    "[OK] Renamed {} classes to match external paths\n",
                                    count
                                );
                            }
                            Ok(_) => {}
                            Err(e) => {
                                eprintln!(
                                    "[WARN]  Warning: Failed to normalize class names: {}\n",
                                    e
                                );
                            }
                        }

                        // Save updated api.json
                        let api_json = to_json_pretty_4space(&api_data)?;
                        fs::write(&api_path, api_json)?;
                        println!("[save] Saved updated api.json\n");

                        if !errors.is_empty() {
                            println!("\nPatch errors:");
                            for error in &errors {
                                println!("  - {}", error);
                            }
                            std::process::exit(1);
                        }
                    }
                    Err(e) => {
                        eprintln!("Error applying patch: {}", e);
                        return Err(e);
                    }
                }
            }

            return Ok(());
        }
        // Legacy memtest commands removed - use "codegen all" instead
        // Memory layout tests are now included in dll/src/lib.rs via include!()
        // Run them with: cd dll && cargo test
        // V2 commands and per-language codegen subcommands are deprecated:
        // there is now only `codegen` (or `codegen all`) which produces every binding.
        ["v2", "dll"]
        | ["v2", "python"]
        | ["v2", "memtest"]
        | ["v2", "c"]
        | ["v2", "cpp"]
        | ["v2", "all"] => {
            println!("Note: 'v2' prefix is deprecated - v2 is now the default.\n");
            println!("Use 'codegen' (alias: 'codegen all') instead.\n");
            let api_data = load_api_json(&api_path)?;
            codegen::v2::generate_all_v2(&api_data, &project_root)?;
            return Ok(());
        }
        ["nfpm", version] => {
            // Generate NFPM configuration YAML from api.json package metadata
            let api_data = load_api_json(&api_path)?;
            let output_dir = project_root.join("target").join("packages");
            println!("[nfpm] Generating nfpm.yaml for version {}...\n", version);
            dllgen::deploy::generate_nfpm_yaml(version, &api_data, &output_dir)?;
            return Ok(());
        }
        ["nfpm"] => {
            // Use latest version if not specified
            let api_data = load_api_json(&api_path)?;
            let version = api_data
                .get_latest_version_str()
                .ok_or_else(|| anyhow::anyhow!("No versions found in api.json"))?;
            let output_dir = project_root.join("target").join("packages");
            println!("[nfpm] Generating nfpm.yaml for version {}...\n", version);
            dllgen::deploy::generate_nfpm_yaml(&version, &api_data, &output_dir)?;
            return Ok(());
        }
        ["reftest", "headless", test_name] => {
            println!("Running headless reftest for: {}", test_name);

            let output_dir = PathBuf::from("target").join("reftest_headless");
            let test_dir = manifest_path.clone().join("working");

            reftest::run_single_reftest_headless(test_name, &test_dir, &output_dir, &settings)?;

            println!("\nHeadless reftest for '{}' complete.", test_name);
            println!("   Debug information has been printed to the console.");
            println!(
                "   Generated images can be found in: {}",
                output_dir.display()
            );

            return Ok(());
        }
        // Debug a single test with LLM assistance
        ["debug", test_name, rest @ ..] => {
            // Parse optional flags and question from remaining args
            let mut add_working_diff = false;
            let mut dry_run = false;
            let mut no_screenshots = false;
            let mut question_parts: Vec<&str> = Vec::new();

            for arg in rest.iter() {
                match *arg {
                    "--add-working-diff" => add_working_diff = true,
                    "--dry-run" => dry_run = true,
                    "--no-screenshots" => no_screenshots = true,
                    other => question_parts.push(other),
                }
            }

            let question = if question_parts.is_empty() {
                None
            } else {
                Some(question_parts.join(" "))
            };

            let config = reftest::debug::DebugConfig {
                test_name: test_name.to_string(),
                question,
                azul_root: project_root.clone(),
                output_dir: PathBuf::from("target").join("debug"),
                add_working_diff,
                dry_run,
                no_screenshots,
                settings: settings.clone(),
            };

            reftest::debug::run_debug_analysis(config)?;

            return Ok(());
        }
        // Regression analysis - walk git history to find when tests changed
        //
        // Usage:
        //   debug-regression <commits.txt>        - Process commits from file (one hash per line)
        //   debug-regression statistics           - Generate report from existing data
        ["debug-regression", "statistics"] => {
            let config = reftest::regression::RegressionConfig {
                azul_root: project_root.clone(),
                refs_file: None,
                refs: vec![],
                test_dir: manifest_path.clone().join("working"),
                output_dir: PathBuf::from("target").join("reftest"),
                settings: settings.clone(),
            };
            reftest::regression::run_statistics(config)?;
            return Ok(());
        }
        ["debug-regression", "visual"] => {
            let config = reftest::regression::RegressionConfig {
                azul_root: project_root.clone(),
                refs_file: None,
                refs: vec![],
                test_dir: manifest_path.clone().join("working"),
                output_dir: PathBuf::from("target").join("reftest"),
                settings: settings.clone(),
            };
            reftest::regression::run_visual_report(config)?;

            // Open in browser
            let report_path = PathBuf::from("target/reftest/regression/visual.html");
            if report_path.exists() {
                println!("Opening report in browser...");
                #[cfg(target_os = "macos")]
                let _ = std::process::Command::new("open").arg(&report_path).spawn();
                #[cfg(target_os = "linux")]
                let _ = std::process::Command::new("xdg-open")
                    .arg(&report_path)
                    .spawn();
                #[cfg(target_os = "windows")]
                let _ = std::process::Command::new("cmd")
                    .args(["/C", "start", report_path.to_str().unwrap()])
                    .spawn();
            }
            return Ok(());
        }
        ["debug-regression", "statistics", "prompt"] => {
            let config = reftest::regression::RegressionConfig {
                azul_root: project_root.clone(),
                refs_file: None,
                refs: vec![],
                test_dir: manifest_path.clone().join("working"),
                output_dir: PathBuf::from("target").join("reftest"),
                settings: settings.clone(),
            };
            reftest::regression::run_statistics_prompt(config)?;
            return Ok(());
        }
        ["debug-regression", "statistics", "send"] => {
            let config = reftest::regression::RegressionConfig {
                azul_root: project_root.clone(),
                refs_file: None,
                refs: vec![],
                test_dir: manifest_path.clone().join("working"),
                output_dir: PathBuf::from("target").join("reftest"),
                settings: settings.clone(),
            };
            reftest::regression::run_statistics_send(config, None)?;
            return Ok(());
        }
        ["debug-regression", "statistics", "send", "-o", output_path] => {
            let config = reftest::regression::RegressionConfig {
                azul_root: project_root.clone(),
                refs_file: None,
                refs: vec![],
                test_dir: manifest_path.clone().join("working"),
                output_dir: PathBuf::from("target").join("reftest"),
                settings: settings.clone(),
            };
            reftest::regression::run_statistics_send(config, Some(PathBuf::from(output_path)))?;
            return Ok(());
        }
        ["debug-regression", file_path] => {
            let path = PathBuf::from(file_path);
            if path.exists() && path.is_file() {
                println!("Running regression analysis from file: {}", path.display());
                let config = reftest::regression::RegressionConfig {
                    azul_root: project_root.clone(),
                    refs_file: Some(path),
                    refs: vec![],
                    test_dir: manifest_path.clone().join("working"),
                    output_dir: PathBuf::from("target").join("reftest"),
                    settings: settings.clone(),
                };
                reftest::regression::run_regression_analysis(config)?;
            } else {
                // Treat as single ref
                println!("Running regression analysis for ref: {}", file_path);
                let config = reftest::regression::RegressionConfig {
                    azul_root: project_root.clone(),
                    refs_file: None,
                    refs: vec![file_path.to_string()],
                    test_dir: manifest_path.clone().join("working"),
                    output_dir: PathBuf::from("target").join("reftest"),
                    settings: settings.clone(),
                };
                reftest::regression::run_regression_analysis(config)?;
            }
            return Ok(());
        }
        ["debug-regression"] => {
            println!("Usage:");
            println!("  azul-doc debug-regression <commits.txt>      - Process commits from file");
            println!("  azul-doc debug-regression <git-ref>          - Process single ref");
            println!(
                "  azul-doc debug-regression visual             - Generate visual HTML report"
            );
            println!(
                "  azul-doc debug-regression statistics         - Generate diff report (stdout)"
            );
            println!(
                "  azul-doc debug-regression statistics prompt  - Generate Gemini prompt with \
                 source"
            );
            println!("  azul-doc debug-regression statistics send    - Send prompt to Gemini API");
            println!(
                "  azul-doc debug-regression statistics send -o <file>  - Save response to file"
            );
            println!();
            println!("Example workflow:");
            println!("  1. Generate commit list:  git rev-list c0e504a3..HEAD > commits.txt");
            println!(
                "  2. Run regression:        cargo run --release -- debug-regression commits.txt"
            );
            println!("  3. View visual report:    cargo run --release -- debug-regression visual");
            println!(
                "  4. View text diffs:       cargo run --release -- debug-regression statistics"
            );
            println!(
                "  5. Generate prompt:       cargo run --release -- debug-regression statistics \
                 prompt > prompt.md"
            );
            println!(
                "  6. Send to Gemini:        cargo run --release -- debug-regression statistics \
                 send -o response.md"
            );
            return Ok(());
        }
        ["reftest", test_name] if *test_name != "open" && *test_name != "headless" => {
            // Run single reftest
            println!("Running reftest for: {}", test_name);

            let output_dir = PathBuf::from("target").join("reftest");
            let config = RunRefTestsConfig {
                test_dir: manifest_path.clone().join("working"),
                output_dir: output_dir.clone(),
                output_filename: "index.html",
                settings: settings.clone(),
            };

            reftest::run_single_reftest(test_name, config)?;

            let report_path = output_dir.join("index.html");
            println!(
                "\nReftest complete. Report generated at: {}",
                report_path.display()
            );

            if report_path.exists() {
                println!("Opening report in browser...");
                #[cfg(target_os = "macos")]
                let _ = std::process::Command::new("open").arg(&report_path).spawn();
            }

            return Ok(());
        }
        ["autodebug", rest @ ..] | ["autodebug", "claude-exec", rest @ ..] => {
            let config = reftest::autodebug::parse_autodebug_args(rest, &project_root, &settings)
                .map_err(|e| anyhow::anyhow!("{}", e))?;
            reftest::autodebug::run_autodebug(config).map_err(|e| anyhow::anyhow!("{}", e))?;
            return Ok(());
        }
        ["autoreview", "apply-midlevel", "triage", rest @ ..] => {
            // Subcommand sugar: `apply-midlevel triage` ≡ `apply-midlevel --triage`.
            // We prepend the flag so `parse_args` sees it like any other option.
            let mut all_args: Vec<String> = vec!["--triage".to_string()];
            all_args.extend(rest.iter().map(|s| s.to_string()));
            let arg_refs: Vec<&str> = all_args.iter().map(|s| s.as_str()).collect();
            let config = reftest::apply_midlevel::parse_args(&arg_refs, &project_root, &settings)
                .map_err(|e| anyhow::anyhow!("{}", e))?;
            reftest::apply_midlevel::run(config).map_err(|e| anyhow::anyhow!("{}", e))?;
            return Ok(());
        }
        ["autoreview", "apply-midlevel", "pending", rest @ ..] => {
            // Subcommand sugar: `apply-midlevel pending` ≡ `apply-midlevel --pending-only`.
            // Walks only commits that already have a queued pre-decision, then exits.
            let mut all_args: Vec<String> = vec!["--pending-only".to_string()];
            all_args.extend(rest.iter().map(|s| s.to_string()));
            let arg_refs: Vec<&str> = all_args.iter().map(|s| s.as_str()).collect();
            let config = reftest::apply_midlevel::parse_args(&arg_refs, &project_root, &settings)
                .map_err(|e| anyhow::anyhow!("{}", e))?;
            reftest::apply_midlevel::run(config).map_err(|e| anyhow::anyhow!("{}", e))?;
            return Ok(());
        }
        ["autoreview", "apply-midlevel", "auto", rest @ ..] => {
            // Subcommand sugar: `apply-midlevel auto` ≡ `apply-midlevel --auto-apply`.
            // No human in the loop: the analyzer classifies every un-processed
            // commit and its tag drives apply/skip/reject automatically.
            let mut all_args: Vec<String> = vec!["--auto-apply".to_string()];
            all_args.extend(rest.iter().map(|s| s.to_string()));
            let arg_refs: Vec<&str> = all_args.iter().map(|s| s.as_str()).collect();
            let config = reftest::apply_midlevel::parse_args(&arg_refs, &project_root, &settings)
                .map_err(|e| anyhow::anyhow!("{}", e))?;
            reftest::apply_midlevel::run(config).map_err(|e| anyhow::anyhow!("{}", e))?;
            return Ok(());
        }
        ["autoreview", "apply-midlevel", "refresh-pending", rest @ ..] => {
            // Subcommand sugar: `apply-midlevel refresh-pending` ≡ `--refresh-pending`.
            // Backfills the analyzer iteration trace for legacy pending entries
            // (those without a saved `iterations`) by replaying the analyzer.
            let mut all_args: Vec<String> = vec!["--refresh-pending".to_string()];
            all_args.extend(rest.iter().map(|s| s.to_string()));
            let arg_refs: Vec<&str> = all_args.iter().map(|s| s.as_str()).collect();
            let config = reftest::apply_midlevel::parse_args(&arg_refs, &project_root, &settings)
                .map_err(|e| anyhow::anyhow!("{}", e))?;
            reftest::apply_midlevel::run(config).map_err(|e| anyhow::anyhow!("{}", e))?;
            return Ok(());
        }
        ["autoreview", "apply-midlevel", rest @ ..] => {
            let config = reftest::apply_midlevel::parse_args(rest, &project_root, &settings)
                .map_err(|e| anyhow::anyhow!("{}", e))?;
            reftest::apply_midlevel::run(config).map_err(|e| anyhow::anyhow!("{}", e))?;
            return Ok(());
        }
        ["telegram-setup"] | ["autoreview", "telegram-setup"] => {
            reftest::telegram::setup_interactive(&settings)
                .map_err(|e| anyhow::anyhow!("{}", e))?;
            return Ok(());
        }
        ["autoreview", rest @ ..] => {
            let config =
                reftest::autoreview::parse_autoreview_args(rest, &project_root, &settings)
                    .map_err(|e| anyhow::anyhow!("{}", e))?;
            reftest::autoreview::run_autoreview(config).map_err(|e| anyhow::anyhow!("{}", e))?;
            return Ok(());
        }
        ["spec", rest @ ..] => {
            let args: Vec<String> = rest.iter().map(|s| s.to_string()).collect();
            spec::run_spec_command(&args, &project_root, &settings)
                .map_err(|e| anyhow::anyhow!("{}", e))?;
            return Ok(());
        }
        ["reftest"] | ["reftest", "open"] => {
            println!("Running local reftests...");
            let open_report = args.get(2) == Some(&"open");

            let output_dir = PathBuf::from("target").join("reftest");
            let config = RunRefTestsConfig {
                // The test files are in `doc/working`
                test_dir: manifest_path.clone().join("working"),
                output_dir: output_dir.clone(),
                output_filename: "index.html",
                settings: settings.clone(),
            };

            // This subcommand IS the `Run reftests` CI step, and that step is in
            // `deploy_pages.needs`. It used to exit 0 unconditionally: 0/312
            // passing, Chrome absent, or no test files found all looked like
            // success, and the release shipped on that. Exit non-zero unless the
            // run actually demonstrated something.
            let outcome = reftest::run_reftests(config)?;

            // Conditions that mean the run proved nothing at all.
            if let Some(reason) = outcome.failure_reason() {
                eprintln!("\nreftest failed: {reason}");
                eprintln!("Report: {}", output_dir.join("index.html").display());
                std::process::exit(1);
            }

            // Regression gate. azul passes a minority of these; requiring all of
            // them would block every deploy, and requiring none is what this
            // command did before (it returned Ok(()) unconditionally, so 0/44 and
            // 44/44 were the same green). So: whatever passed when the baseline
            // was recorded must keep passing.
            // ONE baseline: the oracle is pinned in every environment now.
            //
            // A second, reduced CI list used to live here because CI scored 39/52
            // where a developer machine scored 47/52 on byte-identical azul
            // output. That was not an environment difference to be tolerated — it
            // was `write_hermetic_fontconfig` exporting FONTCONFIG_FILE as a
            // RELATIVE path, which fontconfig resolves against /etc/fonts rather
            // than the cwd, so the hermetic config was never loaded and each
            // machine's Chrome rendered to its own system font settings. With the
            // path canonicalized, CI reports 47/52 and the same five failures as
            // local, so the split list has nothing left to explain.
            let baseline_path =
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("reftest_baseline.txt");
            let baseline_text = std::fs::read_to_string(&baseline_path).map_err(|e| {
                anyhow::anyhow!(
                    "cannot read reftest baseline {}: {e}",
                    baseline_path.display()
                )
            })?;
            let baseline = reftest::parse_baseline(&baseline_text);
            if baseline.is_empty() {
                eprintln!(
                    "\nreftest failed: {} lists no tests, so the regression gate would pass \
                     unconditionally.",
                    baseline_path.display()
                );
                std::process::exit(1);
            }

            let regressions = reftest::regressions_against(&baseline, &outcome.passed_names);
            let gains = reftest::gains_against(&baseline, &outcome.passed_names);

            println!(
                "\nreftest: {}/{} passed ({} failed, {} errored)",
                outcome.passed, outcome.total, outcome.failed, outcome.errored
            );
            if !gains.is_empty() {
                println!(
                    "reftest: {} newly passing (add to {} to lock the gain in): {}",
                    gains.len(),
                    baseline_path.display(),
                    gains.join(", ")
                );
            }
            if !regressions.is_empty() {
                eprintln!(
                    "\nreftest failed: {} test(s) in the baseline stopped passing: {}",
                    regressions.len(),
                    regressions.join(", ")
                );
                eprintln!("Report: {}", output_dir.join("index.html").display());
                std::process::exit(1);
            }

            let report_path = output_dir.join("index.html");
            println!(
                "\nReftest complete. Report generated at: {}",
                report_path.display()
            );

            if open_report && report_path.exists() {
                println!("Opening report in browser...");
                #[cfg(target_os = "macos")]
                let _ = std::process::Command::new("open").arg(&report_path).spawn();
                #[cfg(target_os = "linux")]
                let _ = std::process::Command::new("xdg-open")
                    .arg(&report_path)
                    .spawn();
                #[cfg(target_os = "windows")]
                let _ = std::process::Command::new("start")
                    .arg(&report_path)
                    .spawn();
            }

            return Ok(());
        }
        ["mobile", rest @ ..] => {
            // Install / inspect / drive the iOS + Android toolchains. Takes no
            // api.json, so it works in a tree that has never been codegen'd.
            return mobile::handle_mobile_command(&project_root, &settings, rest);
        }
        ["bundle", rest @ ..] => {
            // A cargo-built binary as a signed, registered macOS .app - what
            // native notifications need. Takes no api.json either.
            return bundle::handle_bundle_command(&project_root, &settings, rest);
        }
        ["subset", rest @ ..] => {
            // `subset list | check [<name> | --all] | print <name> [--types | --functions | --json]`: the subset libraries of api.json
            let api_data = load_api_json(&api_path)?;
            return codegen::v2::subset_cmd::handle_subset_command(&api_data, rest);
        }
        ["codegen", rest @ ..] if rest.contains(&"--subset") => {
            // `codegen --subset <name> [--only c,rust,python] [--out <dir>]`: the bindings of one subset library
            let mut run = match codegen::v2::subset_codegen::SubsetRun::parse(rest) {
                Ok(run) => run,
                Err(message) => anyhow::bail!("{message}"),
            };
            if let Some(start) = start_dir.as_deref() {
                run.out_relative_to(start);
            }
            let api_data = load_api_json(&api_path)?;
            println!("[codegen] Generating the subset {} using v2...\n", run.name);
            codegen::v2::subset_codegen::generate_subset(&api_data, &project_root, &run)?;
            return Ok(());
        }
        ["codegen", rest @ ..] => {
            // `codegen [all] [--only rust] [--out <dir>] [--force] [--jobs <n>]`: the arguments are checked before api.json is read,
            // and api.json is read through the one reading function of the command (codegen/v2/inputs.rs)
            codegen::v2::run::run_command(&project_root, &api_path, rest)?;
            return Ok(());
        }
        ["l10n", rest @ ..] => {
            // `l10n check | report | build`: the words of the site (doc/l10n/), see l10n/mod.rs.
            return l10n::cli::run(rest, &project_root, start_dir.as_deref());
        }
        ["marketing", rest @ ..] => {
            // `marketing [--site <dir>] [--checkout <dir>]`: the pages of the root marketing
            // site, written from the files of the checkout into a finished site, in seconds.
            let options = marketing::parse_args(rest).map_err(anyhow::Error::msg)?;
            return marketing::run(&options, &project_root, start_dir.as_deref(), &settings);
        }
        ["widget-shots", classes, dir, rest @ ..] => {
            // `widget-shots <Class,Class> <dir> [--stage WxH]... [--dark]`: the pictures of a few widgets alone, in their own
            // stage and in each stage named (a stretched or a narrow one), for a look at one widget without the whole site.
            let api_data = load_api_json(&api_path)?;
            let out = match &start_dir {
                Some(start) => start.join(dir),
                None => PathBuf::from(dir),
            };
            let mut stages = Vec::new();
            let mut dark = false;
            let mut i = 0;
            while i < rest.len() {
                match rest[i] {
                    "--dark" => dark = true,
                    "--stage" => {
                        let value = rest.get(i + 1).ok_or_else(|| anyhow::anyhow!("--stage needs WxH"))?;
                        let (w, h) = value.split_once('x').ok_or_else(|| anyhow::anyhow!("--stage {value}: WxH"))?;
                        stages.push((w.parse::<u32>()?, h.parse::<u32>()?));
                        i += 1;
                    }
                    other => anyhow::bail!("widget-shots: unknown argument {other}"),
                }
                i += 1;
            }
            let classes: Vec<String> = classes.split(',').map(str::to_string).collect();
            let written = docgen::widgets::shots(&api_data, &settings, &classes, &stages, dark, &out)
                .map_err(|e| anyhow::anyhow!("widget-shots: {e}"))?;
            for path in &written {
                println!("{}", path.display());
            }
            return Ok(());
        }
        ["widget-snippets", dir] => {
            // `widget-snippets <dir>`: the code of every widget in every language of the widgets page,
            // one file each, for scripts/check_widget_snippets.sh.
            // A folder named on the command line is relative to the folder the tool was started in
            // (the tool itself works in doc/, where the check script would not look for the files).
            let api_data = load_api_json(&api_path)?;
            let out = match &start_dir {
                Some(start) => start.join(dir),
                None => PathBuf::from(dir),
            };
            let written = docgen::widgets::snippets::write_all(&api_data, &out)
                .map_err(|e| anyhow::anyhow!("widget-snippets: {e}"))?;
            println!("[widget-snippets] {written} snippets in {}", out.display());
            return Ok(());
        }
        ["sdk-snippets", dir] => {
            // `sdk-snippets <dir>`: the program of every use case of the Sync SDK page in every
            // language, one file each, for doc/sync_sdk/check_sdk_snippets.py.
            let out = match &start_dir {
                Some(start) => start.join(dir),
                None => PathBuf::from(dir),
            };
            let snippets = docgen::sync_sdk::embedded().map_err(|e| anyhow::anyhow!("sdk-snippets: {e}"))?;
            let written = docgen::sync_sdk::write_all(&snippets, &out)
                .map_err(|e| anyhow::anyhow!("sdk-snippets: {e}"))?;
            println!("[sdk-snippets] {written} programs in {}", out.display());
            return Ok(());
        }
        ["deploy"]
        | ["deploy", ..]
        | ["fast-deploy-with-reftests"]
        | ["fast-deploy-with-reftests", ..] => {
            // Modes: "deploy" (production), "deploy debug" (fast, external CSS),
            // "deploy with-reftests" (debug + run reftests), "fast-deploy-with-reftests" (legacy
            // alias)
            let is_debug = args.len() > 2 && (args[2] == "debug" || args[2] == "with-reftests");
            let run_reftests = (args.len() > 2 && args[2] == "with-reftests")
                || args[1] == "fast-deploy-with-reftests";

            // Debug deploys read the templates from doc/templates at run
            // time, so editing a template needs a deploy, not a rebuild.
            if is_debug {
                crate::live_templates::enable();
                println!("[live-templates] templates are read from doc/templates at run time");
            }

            if run_reftests {
                println!("Starting Azul Deploy with Reftests (external CSS)...");
            } else if is_debug {
                println!("Starting Azul Deploy (debug mode - external CSS)...");
            } else {
                println!("Starting Azul Deploy (production - inline CSS)...");
            }

            // An imprint of the environment that is not complete stops here, before the long part of the build.
            docgen::imprint::load(&project_root, settings.imprint_toml.as_deref()).map_err(anyhow::Error::msg)?;

            let api_data = load_api_json(&api_path)?;
            let config = Config::from_args();
            println!("CONFIG={}", config.print());

            // Create output directory structure
            let root_dir = project_root.join("doc").join("target").join("deploy");

            // Remove stale deploy folder before generating new content. Wipe the
            // whole deploy root (docs + marketing landing) so nothing leaks
            // between runs.
            if root_dir.exists() {
                println!("Removing stale deploy folder...");
                fs::remove_dir_all(&root_dir)?;
            }

            // ---- /ui migration: the whole docs site is generated under
            // <deploy>/ui, leaving the deploy root for the azlin.io-style
            // marketing landing + product stubs (copied in at the end). Every
            // docs path below derives from `output_dir`, so shadowing it here
            // relocates the entire generated site under /ui. A later
            // azul.rs -> azlin.io rename is just the SITE_ROOT constant.
            let output_dir = root_dir.join("ui");

            let image_path = output_dir.join("images");
            let releases_dir = output_dir.join("release");

            fs::create_dir_all(&root_dir)?;
            fs::create_dir_all(&output_dir)?;
            fs::create_dir_all(&image_path)?;
            fs::create_dir_all(&releases_dir)?;

            // Generate documentation (API docs, guide, etc.)
            let inline_css = !is_debug;
            // `image_path` is `<output>/images`, and the output is the docs site
            // served under /ui, so URLs hang off UI_PATH. This was
            // hardcoded to `https://azul.rs/images` from before the site moved
            // under /ui: the deploy wrote every example screenshot to
            // ui/images/ while the index linked /images/, and all of them 404ed.
            let image_url = if is_debug {
                "./images".to_string()
            } else {
                format!("{}/images", docgen::UI_PATH)
            };
            // In debug mode the install commands need a fully qualified host
            // so `curl` resolves to the local dev server, not a relative URL
            // (which would 404). Production keeps the canonical hostname.
            let hostname = if is_debug {
                "http://localhost:8000"
            } else {
                "https://azul.rs"
            };
            println!("Generating documentation (inline_css={})...", inline_css);
            let mut generated =
                docgen::generate_docs(&api_data, &image_path, &image_url, inline_css, hostname)?;
            // The widgets page: its code files and pictures, built with the real widgets.
            let widgets_site = docgen::widgets::build(&api_data, &settings)
                .map_err(|e| anyhow::anyhow!("widgets page: {e}"))?;
            generated.extend(widgets_site.docs);
            for (path, bytes) in &widgets_site.images {
                let target = output_dir.join(path);
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::write(&target, bytes)?;
            }
            for (path, html) in generated {
                let path_real = output_dir.join(&path);
                if let Some(parent) = path_real.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                let mut html_out = html;
                if path.ends_with(".html") {
                    // Clean URLs: internal links lose their .html extension;
                    // the twin <stem>/index.html makes the extensionless URL
                    // resolve on any static server (Pages AND python http.server).
                    html_out = strip_html_links(&html_out);
                    write_page_with_clean_twin(&output_dir, &path, &html_out)?;
                } else {
                    fs::write(&path_real, &html_out)?;
                }
                println!("  [OK] Generated: {}", path);
            }

            // Render every azul-render figure in the guide, every time. The
            // whole set is 5.9s; see render_all_screenshots for why there is no
            // longer a cache. A failure is FATAL: these figures are part of the
            // page, and a docs site with missing ones is worse than a late one.
            match reftest::autodoc::render_all_screenshots(&project_root, &settings) {
                Ok((ok, 0)) => {
                    println!("  [OK] Rendered {} guide screenshot(s)", ok);
                }
                Ok((ok, failed)) => {
                    anyhow::bail!(
                        "{} of {} guide screenshot(s) failed to render",
                        failed,
                        ok + failed,
                    );
                }
                Err(e) => {
                    anyhow::bail!("Screenshot rendering failed: {e}");
                }
            }

            // Copy screenshot PNGs from doc/guide/en/screenshots/ to
            // <deploy>/guide/screenshots/ so the absolute URLs in
            // <figure>/slideshow HTML resolve.
            let screenshots_src = project_root.join("doc/guide/en/screenshots");
            let screenshots_dst = output_dir.join("guide/screenshots");
            if screenshots_src.is_dir() {
                fs::create_dir_all(&screenshots_dst)?;
                let mut copied = 0usize;
                for entry in fs::read_dir(&screenshots_src)? {
                    let entry = entry?;
                    let from = entry.path();
                    if from.extension().map(|e| e == "png").unwrap_or(false) {
                        let to = screenshots_dst.join(from.file_name().unwrap());
                        fs::copy(&from, &to)?;
                        copied += 1;
                    }
                }
                println!(
                    "  [OK] Copied {} screenshot(s) to guide/screenshots/",
                    copied
                );
            }

            // Copy manual images from doc/guide/en/images/ to
            // <deploy>/guide/images/ so standard markdown images resolve.
            let guide_images_src = project_root.join("doc/guide/en/images");
            let guide_images_dst = output_dir.join("guide/images");
            if guide_images_src.is_dir() {
                fs::create_dir_all(&guide_images_dst)?;
                let mut copied = 0usize;
                for entry in fs::read_dir(&guide_images_src)? {
                    let entry = entry?;
                    let from = entry.path();
                    if from.extension().map(|e| e == "png" || e == "jpg" || e == "svg").unwrap_or(false) {
                        let to = guide_images_dst.join(from.file_name().unwrap());
                        fs::copy(&from, &to)?;
                        copied += 1;
                    }
                }
                println!(
                    "  [OK] Copied {} image(s) to guide/images/",
                    copied
                );
            }

            // Verify all example files exist before proceeding
            let examples_dir = project_root.join("examples");
            println!("Verifying example files...");
            let strict_examples = config.deploy_mode == dllgen::deploy::DeployMode::Strict;
            dllgen::deploy::verify_examples(&api_data, &examples_dir, strict_examples)?;

            // Generate releases pages with api.json and examples.zip
            println!("Generating releases pages...");
            let codegen_dir = project_root.join("target").join("codegen");
            generate_release_pages(
                &api_data,
                &releases_dir,
                config.deploy_mode,
                &examples_dir,
                &codegen_dir,
                is_debug,
            )?;

            // Generate releases index page
            let versions = api_data.get_sorted_versions();
            let mut releases_index = dllgen::deploy::generate_releases_index(&versions);
            if is_debug {
                releases_index = releases_index.replace("https://azul.rs", "");
            }
            releases_index = strip_html_links(&releases_index);
            write_page_with_clean_twin(&output_dir, "releases.html", &releases_index)?;
            println!("  [OK] Generated: releases.html");

            // Generate donation page
            println!("Generating donation page...");
            let funding_yaml_bytes = include_str!("../../.github/FUNDING.yml");
            match docgen::donate::generate_donation_page(funding_yaml_bytes) {
                Ok(mut donation_html) => {
                    if is_debug {
                        donation_html = donation_html.replace("https://azul.rs", "");
                    }
                    donation_html = strip_html_links(&donation_html);
                    write_page_with_clean_twin(&output_dir, "donate.html", &donation_html)?;
                    println!("  [OK] Generated: donate.html");
                }
                Err(e) => {
                    eprintln!("  [WARN] Failed to generate donation page: {}", e);
                }
            }

            // Copy static assets
            dllgen::deploy::copy_static_assets(&output_dir)?;

            // Build pagefind index over guide/. Non-fatal — the JS adapter
            // falls back to the API search index when pagefind isn't there.
            println!("Building pagefind index for guide/...");
            if let Err(e) = dllgen::deploy::run_pagefind(&output_dir) {
                eprintln!("  [WARN] pagefind step failed: {}", e);
            }

            // Reftests: either run them live or generate a placeholder page
            let reftest_output_dir = output_dir.join("reftest");
            if run_reftests {
                println!("\nRunning reftests...");
                fs::create_dir_all(&reftest_output_dir)?;

                let reftest_config = RunRefTestsConfig {
                    test_dir: manifest_path.clone().join("working"),
                    output_dir: reftest_output_dir.clone(),
                    output_filename: "index.html",
                    settings: settings.clone(),
                };

                match reftest::run_reftests(reftest_config) {
                    // Deploy is deliberately more lenient than the `reftest` gate:
                    // it still copies the report so a human can look at it. But
                    // "completed" must not be printed over a run that proved
                    // nothing, or the deploy log reads green while shipping
                    // unverified rendering.
                    Ok(outcome) => {
                        match outcome.failure_reason() {
                            Some(reason) => eprintln!("  [WARN] Reftests did not pass: {reason}"),
                            None => println!(
                                "  [OK] Reftests completed: {}/{} passed",
                                outcome.passed, outcome.total
                            ),
                        }
                        let reftest_html = reftest_output_dir.join("index.html");
                        if reftest_html.exists() {
                            reftest::copy_report_html(
                                &reftest_html,
                                &output_dir.join("reftest.html"),
                            )?;
                            println!("  [OK] Copied reftest.html to deploy folder");
                        }
                    }
                    Err(e) => {
                        eprintln!("  [WARN] Reftests failed: {}", e);
                    }
                }
            } else {
                println!("Generating reftest page (placeholder, no live tests)...");
                let test_dir = manifest_path.clone().join("working");
                match reftest::generate_reftest_page(
                    &reftest_output_dir,
                    Some(&test_dir),
                    &settings,
                ) {
                    Ok(_) => {
                        if reftest_output_dir.join("index.html").exists() {
                            reftest::copy_report_html(
                                &reftest_output_dir.join("index.html"),
                                &output_dir.join("reftest.html"),
                            )?;
                            println!("  [OK] Generated: reftest.html");
                        }
                    }
                    Err(e) => {
                        eprintln!("  [WARN] Failed to generate reftest page: {}", e);
                    }
                }
            }

            // ---- Root marketing site (azlin.io style), independent of the
            // /ui docs. Its pages use root-relative links (/flora.css, /ui/,
            // /apps). The files are copied or generated into the deploy root.
            // The same function writes them for `azul-doc marketing`.
            marketing::write_site(&project_root, &root_dir, &api_data, &settings)?;

            // Mirror the /ui page tree with root-level redirect stubs so links
            // from before the /ui move (and bare .html URLs) don't 404. Runs
            // AFTER the marketing landing so real root files are never clobbered.
            match dllgen::deploy::generate_redirect_stubs(&root_dir, &output_dir) {
                Ok(n) => println!("  [OK] Generated {} legacy-URL redirect stub(s)", n),
                Err(e) => eprintln!("  [WARN] Redirect-stub generation failed: {}", e),
            }

            // The hero picture and the closing band of the product pages: a page leaves a marker, and the finished site gets the
            // figure or the band in its place (docgen/hero_devices.rs, docgen/closing_band.rs). It runs before the passes below, so the
            // picture gets its colours and its size like every other. A marker that is left fails the build.
            let hero_list = docgen::hero_devices::load_for_pages(&project_root, settings.require_site_screens)?;
            let filled = docgen::hero_devices::fill_tree(&root_dir, &hero_list)?;
            let left = docgen::hero_devices::markers_left(&root_dir);
            if !left.is_empty() {
                anyhow::bail!("a marker of a hero picture or a closing band is left in the site:\n  {}", left.join("\n  "));
            }
            println!("  [OK] hero pictures and closing bands: {} page(s) filled", filled);

            // The words of the site: the keys of the generators become their English text, the elements get the markers
            // of the script, the pages that are offered get the script and the switcher (l10n/mod.rs).
            let l10n_summary = l10n::pass::run(&root_dir, &project_root, true)?;
            for line in &l10n_summary.lines {
                println!("  [OK] {line}");
            }

            // The description, the one address and the card of every page (docgen/page_meta.rs). It reads the finished words, so it
            // runs after the languages, and before the lists of addresses below.
            let about = docgen::page_meta::run(&root_dir, &project_root.join("doc"), &settings)?;
            println!("  [OK] {} pages say what they are, {} cards drawn", about.pages, about.cards);

            // The colours of the finished site in Display P3, with the chroma raised (docgen/display_p3.rs).
            // The sources keep their sRGB hex values, which the site map tests and the orb read.
            let p3_files = docgen::display_p3::convert_tree(&root_dir)?;
            println!("  [OK] colours: {} file(s) written in Display P3", p3_files);

            // The size of every picture goes into the markup, so that nothing shifts
            // when a picture loads: the pass works on the finished pages, so the
            // markdown of the guide and the templates need no change. A picture with no
            // size that is not on the list of exceptions fails the build.
            let pictures = docgen::img_dims::annotate_tree(&root_dir)?;
            if !pictures.problems.is_empty() {
                anyhow::bail!(
                    "{} picture(s) have no size:\n  {}\nSee docgen/img_dims.rs.",
                    pictures.problems.len(),
                    pictures.problems.iter().take(40).cloned().collect::<Vec<_>>().join("\n  ")
                );
            }
            println!(
                "  [OK] pictures: {} got a size, {} had one, {} address(es) corrected in a twin page ({} pages changed)",
                pictures.sized, pictures.had_size, pictures.fixed, pictures.pages_changed
            );

            // Every picture that shows something becomes a window on its file, with a cutout that can be read, and a press opens all
            // pictures of the page in a row (docgen/pictures.rs, gallery.js). It needs the sizes the pass above wrote.
            let shown = docgen::pictures::dress_tree(&project_root, &root_dir, settings.require_site_screens)?;
            if !shown.problems.is_empty() {
                anyhow::bail!("{} picture(s) cannot be shown:\n  {}", shown.problems.len(), shown.problems.join("\n  "));
            }
            println!("  [OK] gallery: {} pictures on {} pages, {} with a cutout", shown.pictures, shown.pages, shown.cut);

            // The pages of the site map: the sitemap, robots.txt and the search
            // index are written from it, and the finished tree is held against
            // it. A public page with no file, or a planned page that already
            // has one, fails the build here instead of shipping a dead link.
            let site_map = docgen::apps::site_map();
            let mut listed = docgen::site_map::ui_pages_in(&output_dir);
            listed.extend(docgen::site_map::pages_in(&root_dir.join("apps"), "/apps"));
            // The pages of the hidden demos, of the apps that are not linked (`linked = false` in the site map) and of the
            // tools are written, and are not in the sitemap. Nor are the old addresses (`from` of a redirect) and the old
            // addresses of the blog below /ui: they are stubs that forward. So are the dated addresses of the posts below
            // /blog: the sitemap lists each post at its address without the date.
            let hidden = docgen::apps::sitemap_hidden(&site_map);
            listed.extend(docgen::blog::listed_paths(&root_dir.join("blog")));
            listed.retain(|path| !docgen::apps::is_hidden_path(&hidden, path) && path != "/blog/");
            // the address without a detour, the one that the page names as its own
            let listed: Vec<String> = listed.iter().map(|path| docgen::page_meta::served(&root_dir, path)).collect();
            fs::write(root_dir.join("sitemap.xml"), site_map.sitemap_xml(&listed))?;
            fs::write(
                root_dir.join("robots.txt"),
                docgen::site_map::SiteMap::robots_txt(),
            )?;
            fs::write(root_dir.join("site.search.json"), site_map.search_json())?;
            let problems = site_map.verify_tree(&root_dir);
            if !problems.is_empty() {
                anyhow::bail!(
                    "the site map and the generated site disagree:\n  {}",
                    problems.join("\n  ")
                );
            }
            println!("  [OK] sitemap.xml, robots.txt, site.search.json; the site matches site_map.toml");

            // A page may name only a picture that is in the site, and a picture needs a page.
            let shots = docgen::site_screens::verify_tree(&root_dir);
            if !shots.is_empty() {
                anyhow::bail!(
                    "the app screenshots and the pages disagree:\n  {}",
                    shots.join("\n  ")
                );
            }
            println!("  [OK] the pages show the app screenshots of the site");
            // The same for the hero pictures: a page names only a picture that is in the site, and a picture needs a page.
            let heroes = docgen::hero_devices::verify_tree(&root_dir);
            if !heroes.is_empty() {
                anyhow::bail!(
                    "the hero pictures and the pages disagree:\n  {}",
                    heroes.join("\n  ")
                );
            }
            println!("  [OK] the pages show the hero pictures of the site");

            // No page may send its reader to production: links and images are
            // root-relative, and the full address stays in the places that need it.
            let absolute = docgen::site_urls::lint(&root_dir);
            if !absolute.is_empty() {
                anyhow::bail!(
                    "{} page(s) name the site by its full address:\n  {}\nUse a root-relative path \
                     (docgen::UI_PATH). See docgen/site_urls.rs.",
                    absolute.len(),
                    absolute.iter().take(40).cloned().collect::<Vec<_>>().join("\n  ")
                );
            }
            println!("  [OK] no page links the site by its full address");

            if settings.doc_review {
                let pages = docgen::add_review_tool(&root_dir)?;
                println!("  [--] AZUL_DOC_REVIEW: {pages} pages carry the comment tool. Do not publish this site.");
            }

            println!(
                "\nWebsite generated successfully in: {}",
                root_dir.display()
            );
            return Ok(());
        }
        _ => {
            print_cli_help()?;
            anyhow::bail!("Unknown command: '{}'", args[1..].join(" "));
        }
    }

    Ok(())
}

/// Generates release pages for all versions including api.json and examples.zip
fn generate_release_pages(
    api_data: &api::ApiData,
    releases_dir: &std::path::Path,
    deploy_mode: dllgen::deploy::DeployMode,
    examples_dir: &std::path::Path,
    codegen_dir: &std::path::Path,
    is_debug: bool,
) -> anyhow::Result<()> {
    use codegen::CppStandard;
    use dllgen::deploy::{DeployMode, ReleaseAssets};

    let versions = api_data.get_sorted_versions();

    for version in &versions {
        let version_dir = releases_dir.join(version);
        fs::create_dir_all(&version_dir)?;

        // macOS un-quarantine helper. Downloaded files carry
        // com.apple.quarantine; Gatekeeper blocks them until azul is notarized.
        // Linked from the release page next to the macOS downloads.
        fs::write(
            version_dir.join("unquarantine.sh"),
            "#!/bin/sh\n# Remove the macOS quarantine flag from downloaded azul files so\n# \
             Gatekeeper stops blocking them. Usage: sh unquarantine.sh <file>...\nif [ $# -eq 0 \
             ]; then echo \"usage: sh unquarantine.sh <file>...\"; exit 1; fi\nfor f in \"$@\"; \
             do xattr -dr com.apple.quarantine \"$f\" && echo \"un-quarantined: $f\"; done\n",
        )?;

        // Generate C header for this version
        let c_api_code = codegen::generate_c_header(api_data)?;
        fs::write(version_dir.join("azul.h"), &c_api_code)?;
        println!("  [OK] Generated: release/{}/azul.h", version);

        // Generate C++ headers for all supported standards
        let cpp_headers = dllgen::deploy::CppHeaders {
            cpp03: codegen::generate_cpp_header(api_data, CppStandard::Cpp03)?,
            cpp11: codegen::generate_cpp_header(api_data, CppStandard::Cpp11)?,
            cpp14: codegen::generate_cpp_header(api_data, CppStandard::Cpp14)?,
            cpp17: codegen::generate_cpp_header(api_data, CppStandard::Cpp17)?,
            cpp20: codegen::generate_cpp_header(api_data, CppStandard::Cpp20)?,
            cpp23: codegen::generate_cpp_header(api_data, CppStandard::Cpp23)?,
            cppm: codegen::v2::generate_cpp_module_partition(api_data, CppStandard::Cpp20)?,
        };

        // Write individual C++ header files
        fs::write(version_dir.join("azul03.hpp"), &cpp_headers.cpp03)?;
        fs::write(version_dir.join("azul11.hpp"), &cpp_headers.cpp11)?;
        fs::write(version_dir.join("azul14.hpp"), &cpp_headers.cpp14)?;
        fs::write(version_dir.join("azul17.hpp"), &cpp_headers.cpp17)?;
        fs::write(version_dir.join("azul20.hpp"), &cpp_headers.cpp20)?;
        fs::write(version_dir.join("azul23.hpp"), &cpp_headers.cpp23)?;
        fs::write(version_dir.join("azul.cppm"), &cpp_headers.cppm)?;
        println!(
            "  [OK] Generated: release/{}/azul*.hpp (all C++ versions)",
            version
        );

        // Per-demo "run as a web app" Dockerfiles. Copy the Dockerfile of every app of
        // scripts/demo_apps.toml that has `docker = true` (the ONE list of the apps, the one the
        // release page's Web rows come from) to release/<version>/<Package>.Dockerfile, named
        // after the PACKAGE like every other asset of the app (the page links that name; a copy
        // named after the directory is a file nothing links), with the ARG default pinned to this
        // release, so the links resolve to a `docker build`-able URL. Best-effort: a missing
        // source (running outside the repo) just skips that demo.
        let repo_root = examples_dir.parent().unwrap_or(examples_dir);
        let mut dockerfiles = 0usize;
        for (src, published) in
            dllgen::demo_apps::dockerfile_copies(&dllgen::demo_apps::Manifest::embedded())
        {
            if let Ok(contents) = fs::read_to_string(repo_root.join(&src)) {
                let pinned = contents.replace(
                    "ARG AZUL_VERSION=0.2.0",
                    &format!("ARG AZUL_VERSION={version}"),
                );
                if fs::write(version_dir.join(&published), pinned).is_ok() {
                    dockerfiles += 1;
                }
            }
        }
        println!(
            "  [OK] Generated: release/{}/<Package>.Dockerfile (web/Docker, {} apps)",
            version, dockerfiles
        );

        // Copy per-language (non-whitelist) bindings + scaffolding so that the
        // go/haskell/ada/pascal/zig/cobol/fortran/perl/php/lisp/smalltalk/vb6/
        // freebasic/algol68/powershell install steps' `curl` targets resolve.
        // Same idea as the azul.h / azul*.hpp writes just above, but the
        // sources are the `codegen all` outputs (+ a few `examples/` files).
        if let Err(e) =
            dllgen::deploy::copy_language_bindings(version, &version_dir, codegen_dir, examples_dir)
        {
            eprintln!("  [WARN] Failed to copy per-language bindings: {}", e);
        }

        // Java (JNA) bindings are ~6.4k per-type files — too many to expose as
        // individual URLs like the other languages, so ship them as one zip.
        if let Err(e) = dllgen::deploy::create_java_bindings_zip(&version_dir, codegen_dir) {
            eprintln!("  [WARN] Failed to create azul-java.zip: {}", e);
        }

        // Generate api.json for this version
        if let Some(version_data) = api_data.get_version(version) {
            let api_json = to_json_pretty_4space(&version_data)?;
            fs::write(version_dir.join("api.json"), &api_json)?;
            println!("  [OK] Generated: release/{}/api.json", version);
        }

        // Generate LICENSE files using cargo-license
        if let Err(e) = dllgen::deploy::generate_license_files(version, &version_dir) {
            eprintln!("  [WARN] Failed to generate license files: {}", e);
        } else {
            println!("  [OK] Generated: release/{}/LICENSE-*.txt", version);
        }

        // Generate examples.zip for this version (reads paths from api.json)
        if let Err(e) = dllgen::deploy::create_examples(
            version,
            &version_dir,
            &c_api_code,
            &cpp_headers,
            api_data,
            examples_dir,
        ) {
            eprintln!("  [WARN] Failed to create examples.zip: {}", e);
        } else {
            println!("  [OK] Generated: release/{}/examples.zip", version);
        }

        // The languages that get a bundle tile on the release page — from
        // api.json, not from what happens to be in the directory.
        let bundle_keys: Vec<String> = api_data
            .get_version(version)
            .map(|v| {
                dllgen::bundles::bundle_maps(&v.installation)
                    .keys()
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();

        // Pre-rendered binding bundles + the self-contained Rust crate
        // (dllgen::bundles). Built from the loose files written above and the
        // api.json `bundle` maps; a map entry whose file is missing is fatal
        // in strict mode — a bundle the install steps `tar xzf` must be whole.
        if let Some(version_data) = api_data.get_version(version) {
            match dllgen::bundles::create_bindings_bundles(
                version,
                &version_dir,
                codegen_dir,
                &version_data.installation,
            ) {
                Ok(report) => {
                    println!(
                        "  [OK] Generated: release/{}/{{{}}}",
                        version,
                        report.written.join(",")
                    );
                    if !report.missing.is_empty() {
                        if deploy_mode == DeployMode::Strict {
                            anyhow::bail!(
                                "Deploy failed: binding bundles for version {} are incomplete:\n  \
                                 {}",
                                version,
                                report.missing.join("\n  ")
                            );
                        }
                        eprintln!(
                            "  [WARN] binding bundles incomplete (run `azul-doc codegen all`):\n  \
                             {}",
                            report.missing.join("\n  ")
                        );
                    }
                    dllgen::deploy::drop_loose_packages(&version_dir)?;
                }
                Err(e) => {
                    if deploy_mode == DeployMode::Strict {
                        anyhow::bail!(
                            "Deploy failed: binding bundles for version {}: {}",
                            version,
                            e
                        );
                    }
                    eprintln!("  [WARN] Failed to create binding bundles: {}", e);
                }
            }
        }

        // Collect asset information (for HTML generation and validation)
        let assets = ReleaseAssets::collect(&version_dir, &bundle_keys);

        // In strict/CI mode, fail if binary assets are missing
        if deploy_mode == DeployMode::Strict {
            if let Err(missing) = assets.validate_binary_assets() {
                anyhow::bail!(
                    "Deploy failed: Missing binary assets for version {}: {:?}\nIn CI mode, all \
                     binary assets must be present before deployment.",
                    version,
                    missing
                );
            }
        } else {
            // In local mode, create placeholder files for missing build artifacts
            for asset in dllgen::deploy::BinaryAsset::all() {
                let file_path = version_dir.join(asset.filename);
                if !file_path.exists() {
                    println!(
                        "  [WARN] Missing build artifact: release/{}/{} - creating placeholder",
                        version, asset.filename
                    );
                    fs::write(
                        &file_path,
                        format!(
                            "# Placeholder - build artifact not available\n# Version: {}\n# File: \
                             {}\n",
                            version, asset.filename
                        ),
                    )?;
                }
            }
            // Re-collect assets after creating placeholders
            let assets = ReleaseAssets::collect(&version_dir, &bundle_keys);

            // Generate release HTML page with dynamic sizes
            let mut release_html = strip_html_links(&dllgen::deploy::generate_release_html(
                version, api_data, &assets,
            ));
            // Same rewrite every other page gets: without it a local preview
            // loads the production stylesheets over the network.
            if is_debug {
                release_html = release_html.replace("https://azul.rs", "");
            }
            // Twin release/<version>/index.html lands INSIDE the artifact
            // dir, making the extensionless /release/<version> URL resolve.
            write_page_with_clean_twin(&releases_dir, &format!("{version}.html"), &release_html)?;
            println!("  [OK] Generated: release/{}.html", version);
        }

        // Generate release HTML page with dynamic sizes (for strict mode, after validation)
        if deploy_mode == DeployMode::Strict {
            let assets = ReleaseAssets::collect(&version_dir, &bundle_keys);
            let mut release_html = strip_html_links(&dllgen::deploy::generate_release_html(
                version, api_data, &assets,
            ));
            // Same rewrite every other page gets: without it a local preview
            // loads the production stylesheets over the network.
            if is_debug {
                release_html = release_html.replace("https://azul.rs", "");
            }
            // Twin release/<version>/index.html lands INSIDE the artifact
            // dir, making the extensionless /release/<version> URL resolve.
            write_page_with_clean_twin(&releases_dir, &format!("{version}.html"), &release_html)?;
            println!("  [OK] Generated: release/{}.html", version);
        }
    }

    Ok(())
}

fn load_api_json(api_path: &PathBuf) -> anyhow::Result<api::ApiData> {
    let api_json_str = fs::read_to_string(&api_path)
        .with_context(|| format!("Failed to read api.json from {}", api_path.display()))?;
    let api_data =
        api::ApiData::from_str(&api_json_str).context("Failed to parse API definition")?;

    Ok(api_data)
}

/// Find the patches directory, trying multiple locations
fn find_patches_dir(project_root: &PathBuf) -> anyhow::Result<PathBuf> {
    // Try locations in order of priority
    let candidates = [
        // 1. Standard location relative to project root
        project_root.join("target").join("autofix").join("patches"),
        // 2. Current working directory's target/autofix/patches
        PathBuf::from("target").join("autofix").join("patches"),
        // 3. If we're in doc/, go up one level
        PathBuf::from("..")
            .join("target")
            .join("autofix")
            .join("patches"),
        // 4. If we're in target/, look in autofix/patches
        PathBuf::from("autofix").join("patches"),
    ];

    for candidate in &candidates {
        if candidate.exists() && candidate.is_dir() {
            // Check if it has any .patch.json files
            if let Ok(entries) = fs::read_dir(candidate) {
                let has_patches = entries
                    .filter_map(|e| e.ok())
                    .any(|e| e.path().extension().map_or(false, |ext| ext == "json"));
                if has_patches {
                    return Ok(candidate.clone());
                }
            }
        }
    }

    // Default to the standard location even if it doesn't exist yet
    let default = project_root.join("target").join("autofix").join("patches");
    if default.exists() {
        Ok(default)
    } else {
        anyhow::bail!(
            "No patches directory found. Generate patches first with:\n  azul-doc autofix \
             difficult remove <items...>\n  azul-doc autofix remove <Type.method>\n\nExpected \
             location: {}",
            default.display()
        )
    }
}

fn print_cli_help() -> anyhow::Result<()> {
    println!("Azul Documentation and Deployment Tool");
    println!();
    println!("Usage:");
    println!("  azul-doc <command> [options]");
    println!();
    println!("Commands:");
    println!();
    println!("  mobile (iOS + Android toolchains and devices):");
    println!("    mobile doctor                 - What is installed / missing on both platforms");
    println!("    mobile install android|ios|all");
    println!("                                  - Plan, confirm, install (idempotent). --yes to");
    println!("                                    run unattended, --dry-run to preview only");
    println!("    mobile env                    - Print the SDK environment, eval-able");
    println!("    mobile check                  - cargo check every mobile target (needs no SDK)");
    println!("    mobile emulator | simulator   - Boot a device headlessly and wait for it");
    println!("    mobile build <platform> <crate>");
    println!("    mobile run   <platform> <crate> [--e2e <scenario.json>]");
    println!("                                  - Build, install, launch, screenshot, report.");
    println!("                                    --e2e replays a scenario's input ops through");
    println!("                                    adb / baguette and names every op a host");
    println!("                                    driver cannot express");
    println!();
    println!("  desktop apps:");
    println!("    bundle macos <crate>          - Wrap the built binary in a signed, registered");
    println!("                                    .app in ~/Applications (native notifications");
    println!("                                    need one). `bundle` alone lists the options");
    println!();
    println!("  subset libraries (api.json#subsets):");
    println!("    subset list                   - The subsets, their size and their ABI hash");
    println!("    subset check [<name> | --all] - The closure, the leak guard (no window, dom, css or gl),");
    println!("                                    main_only, the lists against each other");
    println!("    subset print <name> [--types | --functions | --json]");
    println!("    codegen --subset <name> [--only c,rust,python] [--out <dir>]");
    println!("                                  - The bindings of one subset library into");
    println!("                                    <out>/subsets/<name>/ (default out: target/codegen)");
    println!();
    println!("  testing:");
    println!("    reftest                       - Run all reftests (open report in browser)");
    println!("    reftest open                  - Same as 'reftest'");
    println!("    reftest <test_name>           - Run a single reftest by name");
    println!("    reftest headless <test_name>  - Run single test without Chrome reference");
    println!();
    println!("  DEBUG (single test analysis):");
    println!("    debug <test_name>             - Debug test with Gemini LLM analysis");
    println!("    debug <test_name> --dry-run   - Generate prompt without calling API");
    println!("    debug <test_name> --add-working-diff");
    println!("                                  - Include current git diff in prompt");
    println!("    debug <test_name> --no-screenshots");
    println!("                                  - Exclude screenshots (saves tokens)");
    println!("    debug <test_name> <question>  - Ask specific question about the test");
    println!();
    println!("  DEBUG-REGRESSION (git history analysis):");
    println!("    debug-regression              - Show usage for regression testing");
    println!("    debug-regression <git-ref>    - Process single commit/branch/tag");
    println!("    debug-regression <file.txt>   - Process commits from file (one per line)");
    println!("    debug-regression visual       - Generate visual HTML report with screenshots");
    println!("    debug-regression statistics   - Generate diff report for all processed commits");
    println!("    debug-regression statistics prompt");
    println!("                                  - Generate Gemini prompt from statistics");
    println!("    debug-regression statistics send");
    println!("                                  - Send prompt to Gemini API, print response");
    println!("    debug-regression statistics send -o <file>");
    println!("                                  - Send prompt to Gemini API, save to file");
    println!();
    println!("  autoreview (code quality review with parallel agents):");
    println!("    autoreview                    - Review all source files (20 agents)");
    println!("    autoreview --agents=N         - Use N concurrent agents");
    println!("    autoreview --file=PATTERN     - Only review files matching pattern");
    println!("    autoreview --model=MODEL      - Override Claude model (e.g. opus)");
    println!("    autoreview --timeout=SECS     - Agent timeout (default: 1200)");
    println!("    autoreview --dry-run          - Generate prompts without running agents");
    println!("    autoreview --status           - Show review progress");
    println!("    autoreview --retry-failed     - Re-queue failed reviews");
    println!("    autoreview --force            - Re-queue reviews that are already done");
    println!("    autoreview --rewrite-source[=KINDS]");
    println!("                                  - One low-cost agent per file (default");
    println!("                                    claude-sonnet-5-5, 6 at once) lists findings (crash");
    println!("                                    risks, global state, allocations, untested code,");
    println!("                                    idioms, naming, ...) and makes only the kinds edits:");
    println!("                                    comments (default), newlines, variables (renames");
    println!("                                    of too-short locals), fmt (rustfmt, nightly if");
    println!("                                    installed, with the root rustfmt.toml). Each edit is");
    println!("                                    checked or the file is put back. idioms / everything");
    println!("                                    apply findings unchecked: at most 5 files via --file.");
    println!("                                    Tracked .rs files under core css layout dll doc");
    println!("                                    examples; each prompt carries repository context;");
    println!("                                    resumable. [--file=PATTERN] [--agents=N] [--model=M]");
    println!("                                    [--effort=LEVEL] [--timeout=SECS] [--max-bytes=N]");
    println!("                                    [--coverage=LCOV] [--dry-run] [--status]");
    println!("                                    [--retry-failed] [--force]");
    println!("    autoreview merge --rewrite-source[=KINDS] [--out=PATH]");
    println!("                                  - That run's findings as one todo list, by category");
    println!("                                    then file (no agent). Default: doc/target/");
    println!("                                    autoreview/rewrite-source/<kinds>/merge/todo.md");
    println!(
        "    autoreview small-fixes         - Fix small issues in parallel (docs, style, minor \
         bugs)"
    );
    println!(
        "    autoreview midlevel-fixes     - Fix mid-level issues sequentially (dedup, refactor)"
    );
    println!(
        "    autoreview summarize-highlevel - For each committed review report, ask a low-effort"
    );
    println!(
        "                                    agent whether its high-LEVEL / architectural finding"
    );
    println!("                                    still applies, and append one bullet to");
    println!(
        "                                    scripts/HIGHLEVEL_SUPERPLAN.md (sequential, \
         resumable,"
    );
    println!(
        "                                    NO commits). [--reference=<branch>] [--model=<name>]"
    );
    println!("                                    [--limit=N] [--timeout=SECS]  (default ref:");
    println!("                                    midlevel-fixes-reference)");
    println!("    autoreview merge              - Merge reports into a single checklist");
    println!("    autoreview process            - Implement checklist items (one commit each)");
    println!(
        "    autoreview apply-midlevel     - Interactively replay commits from a reference branch"
    );
    println!(
        "                                    --reference=<branch/tag> [--base=<ref>] \
         [--model=<name>]"
    );
    println!(
        "                                    [--no-telegram] [--triage] [--pending-only] \
         [--auto-apply]"
    );
    println!("                                    [--limit=N] [--last=N] [--retries=N]");
    println!(
        "                                    --last=N windows to the most recent N commits of the"
    );
    println!(
        "                                    range (resume the un-applied tail after lost \
         progress)."
    );
    println!(
        "                                    Pending pre-decisions (from `triage`) auto-apply"
    );
    println!(
        "                                    without prompting; failures retry up to --retries=3"
    );
    println!(
        "                                    (concurrent-build errors wait 60s, real errors 5s"
    );
    println!("                                    with a hint to the agent). After N failures the");
    println!(
        "                                    entry is recorded as Rejected and the loop continues."
    );
    println!(
        "                                    The apply agent now produces `follow-up: ` commits"
    );
    println!("                                    for any 'also do X' work in the agreed PLAN.");
    println!("                                    --limit=N stops the session after N decisions.");
    println!("    autoreview apply-midlevel triage");
    println!(
        "                                  - Same flags as apply-midlevel, but skips the apply"
    );
    println!("                                    agent entirely. Runs only the ~30s analyzer per");
    println!(
        "                                    commit and saves your decision to progress.json:"
    );
    println!("                                      apply/refine→apply  → queued in `pending` for");
    println!("                                                            a later unattended run");
    println!("                                      skip / reject       → finalized immediately");
    println!("                                    Pair with --limit=N to triage 5–10 commits at a");
    println!("                                    time, then break and resume later.");
    println!("    autoreview apply-midlevel auto");
    println!(
        "                                  - Sugar for --auto-apply. fully unattended: the \
         analyzer"
    );
    println!(
        "                                    classifies every un-processed commit and acts on its \
         tag"
    );
    println!(
        "                                    with no human in the loop and no prior triage needed:"
    );
    println!(
        "                                      [keep]/[wire]/[refactor] → apply (retries up to N)"
    );
    println!(
        "                                      [done]    → skip (already fixed in the drifted \
         tree)"
    );
    println!("                                      [reject]  → reject");
    println!("                                      [unclear] → skip for human review");
    println!(
        "                                    Add --auto-apply-unclear to apply [unclear] too."
    );
    println!(
        "                                    Walks all commits in order; pair with --limit=N for"
    );
    println!(
        "                                    batches. Skips/rejects are recorded so re-runs \
         resume."
    );
    println!("    autoreview apply-midlevel pending");
    println!("                                  - Sugar for --pending-only. Applies only commits");
    println!(
        "                                    you already pre-decided in a triage pass, in commit"
    );
    println!(
        "                                    order, then exits. Un-triaged commits are skipped"
    );
    println!(
        "                                    (not prompted) — so a queue of 5–10 pre-decisions"
    );
    println!("                                    runs to completion unattended and stops.");
    println!("    autoreview apply-midlevel refresh-pending");
    println!(
        "                                  - Sugar for --refresh-pending. For any legacy pending"
    );
    println!("                                    entry (from before the full iteration trace was");
    println!(
        "                                    saved), replays the analyzer + saved feedback so"
    );
    println!(
        "                                    the locked-in agreed plan matches what you saw at"
    );
    println!(
        "                                    triage. Run this once after upgrading, before the"
    );
    println!("                                    next `apply-midlevel pending`.");
    println!(
        "    assemble-context              - Per shipping guide page: fact-check the prose against"
    );
    println!(
        "                                    the source at HEAD and append verbatim `## Sources`"
    );
    println!(
        "                                    excerpts, so a tool-less writing model can rewrite \
         the"
    );
    println!("                                    page from the bundle alone. Output lands in");
    println!("                                    doc/target/assemble-context/.");
    println!(
        "                                    [--page=SLUG] [--agents=N] [--model=M] [--timeout=S]"
    );
    println!("                                    [--no-agent] (machine checks only) [--dry-run]");
    println!(
        "    autoreview autodoc            - Generate guide pages from doc/autodoc-groups.toml"
    );
    println!("                                    [--agents=N] [--file=GROUP_ID] [--dry-run]");
    println!(
        "    autoreview autodoc-check      - Detect guide pages whose tracked source files have"
    );
    println!("                                    changed since generation (writes outdated.md)");
    println!("                                    [--strict] (exits non-zero on any staleness)");
    println!(
        "    autoreview autodoc-screenshots - Render `azul-render` blocks in guide pages to PNG"
    );
    println!("    telegram-setup                - Pair azul-doc with a Telegram bot so prompts");
    println!("                                    (apply-midlevel etc.) mirror to your phone");
    println!();
    println!("  autofix (synchronize workspace types with api.json):");
    println!("    autofix                       - Analyze and generate patches for api.json");
    println!("    autofix run                   - Same as 'autofix'");
    println!("    autofix explain               - Explain what generated patches will do");
    println!("    autofix list <Type>           - List functions for a type (source vs api.json)");
    println!("    autofix add <Type.method>     - Add function(s) to api.json");
    println!("    autofix add <Type.*>          - Add all public methods of a type");
    println!("    autofix add <T.a> <T.b> ..    - Several in one run (one index build)");
    println!("    autofix add <Type.name> --fn <crate::path::free_fn>");
    println!("                                  - A function whose body calls a free function");
    println!("    autofix remove <Type.method>  - Remove function from api.json");
    println!("    autofix apply                 - Apply patches from target/autofix/patches");
    println!("    autofix apply <file|dir>      - Apply a patch file or directory");
    println!("    autofix apply safe <dir>      - Apply and delete safe (path-only) patches");
    println!("    autofix difficult remove ...  - Remove multiple functions/types at once");
    println!();
    println!("  autofix DEBUG (inspect type resolution):");
    println!("    autofix debug type <name>     - Show type definition in workspace index");
    println!("    autofix debug chain <name>    - Show recursive type resolution chain");
    println!("    autofix debug api <name>      - Compare workspace vs api.json for a type");
    println!("    autofix debug file <path>     - Debug parsing of a specific file");
    println!("    autofix difficult             - Rank types by FFI difficulty");
    println!("    autofix internal              - Show types that should be internal-only");
    println!("    autofix modules               - Show types in wrong modules");
    println!(
        "    autofix deps                  - Analyze function dependencies on difficult types"
    );
    println!();
    println!("  API management:");
    println!("    normalize                     - Normalize/reformat api.json");
    println!("    dedup                         - Remove duplicate types from api.json");
    println!("    print [options]               - Print API information");
    println!();
    println!("  discovery (find unindexed types):");
    println!("    discover                      - Scan workspace for all unindexed types");
    println!("    discover <pattern>            - Scan for types matching pattern");
    println!();
    println!("  code generation:");
    println!("    codegen                       - Generate every binding + DLL API + memtest");
    println!("                                    into target/codegen (alias: codegen all). Files are");
    println!("                                    written only when they changed; inputs.json, outputs.json");
    println!("                                    and .key describe the run, and a folder that holds the");
    println!("                                    output of the same key is left as it is");
    println!("    codegen --force               - Run even when the folder holds the output of the same key");
    println!("    codegen --jobs <n>            - Run the steps on <n> threads (default: one per core)");
    println!("    codegen --only rust           - Only the three Rust files (dll_api_internal.rs,");
    println!("                                    dll_api_external.rs, reexports.rs: 38 MB, nothing");
    println!("                                    else is written or replaced)");
    println!("    codegen ... --out <dir>       - Write into <dir> instead of target/codegen; a full");
    println!("                                    run takes a missing or empty <dir>, or one that holds");
    println!("                                    the outputs.json of an earlier full run");
    println!("                                    Other per-language forms (codegen c, ..) were");
    println!("                                    removed.");
    println!();
    println!("  packaging:");
    println!("    nfpm                          - Generate nfpm config (latest version)");
    println!("    nfpm <version>                - Generate nfpm config for specific version");
    println!();
    println!("  deployment:");
    println!("    deploy                        - Build and deploy (production, inline CSS)");
    println!("    deploy debug                  - Deploy in debug mode (external CSS)");
    println!("    deploy with-reftests          - Debug deploy + run reftests");
    println!();
    println!("  spec (W3C specification verification):");
    println!("    spec                          - Show spec subcommand help");
    println!("    spec download                 - Download all W3C specs locally");
    println!("    spec tree                     - Display the CSS feature skill tree");
    println!("    spec paragraphs               - All paragraphs grouped by feature");
    println!("    spec review <feature>         - Generate review prompt (saves to file)");
    println!("    spec review <feature> --stage=impl");
    println!("                                  - Generate implementation-level review prompt");
    println!("    spec send <feature>           - Send review prompt to Gemini API");
    println!("    spec send <feature> --stage=impl");
    println!("                                  - Send implementation review to Gemini API");
    println!("    spec build-all                - Build all prompts for all features");
    println!("    spec claude-exec              - Run parallel Claude agents on prompts");
    println!("    spec claude-exec --status     - Show agent execution progress");
    println!("    spec claude-exec --collect    - Cherry-pick agent commits");
    println!("    spec claude-exec --cleanup    - Remove all agent worktrees");
    println!("    spec status                   - Show verification status for all features");
    println!("    spec next                     - Show the next feature to verify");
    println!("    spec holistic                 - Generate holistic analysis from all results");
    println!("    spec paragraphs <feature>     - Paragraphs for one feature (with text)");
    println!("    spec annotations              - Scan source for +spec: annotations");
    println!();
    println!("  E2E TESTS:");
    println!("    e2e <file-or-dir.json> [--filter <substr>] [--list] [--jobs N] [--keep-going]");
    println!("                                  - Run e2e JSON scenarios headlessly (what CI's");
    println!("                                    e2e_headless runs). The first red step ends a");
    println!("                                    scenario; --keep-going goes on and reports");
    println!("                                    every red step of every scenario.");
    println!();
    println!("  E2E TEST GENERATION:");
    println!("    gen-e2e <txt> <out-dir>       - Fan out LLM agents: one line of <txt>");
    println!("                                    -> one validated e2e JSON test in <out-dir>");
    println!("      [--jobs N] [--model M] [--effort E] [--claude-api-key <key>]");
    println!("      [--limit N] [--filter <tag>] [--dry-run] [--redo] [--prune]");
    println!("      [--review-batch N] [--review-model M] [--review-effort E]");
    println!("                                    incremental: a line is done when its artifact");
    println!("                                    exists AND passes the gate (content-hashed, so");
    println!("                                    the corpus can be regenerated/reordered).");
    println!("                                    --limit N = generate N more; --dry-run reports");
    println!("                                    total/done/to-generate/stale; --prune removes");
    println!("                                    artifacts no corpus line claims; --redo = all.");
    println!("                                    --review-batch N (implies --limit N): generate");
    println!("                                    N, RUN exactly those N in-process, have ONE");
    println!("                                    agent review them against their corpus lines +");
    println!("                                    the current prompt, write <out-dir>/_review-");
    println!("                                    <id>.md, then STOP. You then edit build_prompt");
    println!("                                    in doc/src/gene2e.rs and rebuild — a deliberate");
    println!("                                    gate; the review never edits the prompt itself.");
    println!();
    println!("  other:");
    println!("    v2 dll                        - Generate v2 DLL bindings");
    println!();
    Ok(())
}

// ===========================================================================
// Clean-URL layer (2026-07-04): rendered pages must not contain ".html"
// links. Every internal href is rewritten to its extensionless form and
// every page is written TWICE - <name>.html (legacy inbound links) and
// <name>/index.html (serves the clean URL on GitHub Pages and on
// `python -m http.server` alike).
// ===========================================================================

/// Rewrite internal `.html` hrefs (azul.rs-absolute or root-relative) to
/// extensionless clean URLs, preserving #fragments and ?queries. External
/// links and non-href occurrences of ".html" are left untouched.
fn strip_html_links(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(pos) = rest.find("href=") {
        let (head, tail) = rest.split_at(pos + 5);
        out.push_str(head);
        let mut chars = tail.chars();
        let quote = match chars.next() {
            Some(q @ ('"' | '\'')) => q,
            _ => {
                rest = tail;
                continue;
            }
        };
        let after_quote = &tail[1..];
        let Some(end) = after_quote.find(quote) else {
            rest = tail;
            continue;
        };
        let url = &after_quote[..end];
        out.push(quote);
        out.push_str(&clean_internal_url(url));
        out.push(quote);
        rest = &after_quote[end + 1..];
    }
    out.push_str(rest);
    out
}

/// `/ui/guide/installation.html#anchor` -> `/ui/guide/installation#anchor`;
/// `/ui/guide/index.html` -> `/ui/guide`; external URLs pass through.
fn clean_internal_url(url: &str) -> String {
    let internal = url.starts_with("https://azul.rs/") || url.starts_with('/');
    if !internal {
        return url.to_string();
    }
    // Split off #fragment and ?query (first of either wins).
    let split_at = url.find(['#', '?']).unwrap_or(url.len());
    let (path, suffix) = url.split_at(split_at);
    let new_path = if let Some(stripped) = path.strip_suffix("/index.html") {
        if stripped.is_empty() { "/" } else { stripped }.to_string()
    } else if let Some(stripped) = path.strip_suffix(".html") {
        stripped.to_string()
    } else {
        return url.to_string();
    };
    format!("{new_path}{suffix}")
}

/// Write `dir/<rel>` AND, when `rel` is `<stem>.html` (not index.html),
/// `dir/<stem>/index.html` with the same content.
fn write_page_with_clean_twin(dir: &std::path::Path, rel: &str, html: &str) -> anyhow::Result<()> {
    let path = dir.join(rel);
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    fs::write(&path, html)?;
    if let Some(stem) = rel.strip_suffix(".html") {
        if !stem.is_empty() && !stem.ends_with("index") && !stem.ends_with('/') {
            let clean_dir = dir.join(stem);
            fs::create_dir_all(&clean_dir)?;
            fs::write(clean_dir.join("index.html"), html)?;
        }
    }
    Ok(())
}
