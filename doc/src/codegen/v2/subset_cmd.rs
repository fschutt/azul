//! `azul-doc subset list | check | print`: the subsets of `api.json#subsets`, read through [`super::subset::subset_ir`].
//!
//! ```text
//! azul-doc subset list                               the subsets, their size and their ABI hash
//! azul-doc subset check [<name> | --all]             the closure, the leak guard, main_only, the lists against each other
//! azul-doc subset print <name> [--types | --functions | --json]
//! ```
//!
//! `check` exits with an error when a subset has a leak or the lists do not fit together, so a CI job can run it as it is.

use std::collections::BTreeMap;

use anyhow::{bail, Result};
use indexmap::IndexMap;

use super::subset::{check_set, subset_ir, Subset};
use super::{abi_guard::hex_literal, build_ir_from_api, CodegenIR};
use crate::api::{ApiData, SubsetData};

const USAGE: &str = "usage: azul-doc subset list | check [<name> | --all] | print <name> [--types | --functions | --json]";

/// The subsets of the newest version of `api_data`.
fn subsets_of(api_data: &ApiData) -> Result<IndexMap<String, SubsetData>> {
    let version = api_data
        .get_latest_version_str()
        .ok_or_else(|| anyhow::anyhow!("No versions found in api.json"))?;
    let data = api_data
        .get_version(version)
        .ok_or_else(|| anyhow::anyhow!("Version {version} not found"))?;
    Ok(data.subsets.clone())
}

/// The subsets a command names: one by its name, or all of them.
fn selected<'a>(subsets: &'a IndexMap<String, SubsetData>, which: Option<&str>) -> Result<Vec<(&'a String, &'a SubsetData)>> {
    match which {
        None | Some("--all") => Ok(subsets.iter().collect()),
        Some(name) => match subsets.get_key_value(name) {
            Some((k, v)) => Ok(vec![(k, v)]),
            None => bail!(
                "no subset `{name}` in api.json (it has: {})",
                subsets.keys().cloned().collect::<Vec<_>>().join(", ")
            ),
        },
    }
}

/// The counts of the types of a subset by module, `storage 57, vec 24`.
fn by_module(subset: &Subset, names: &std::collections::BTreeSet<String>) -> String {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for t in names {
        let module = subset.ir.type_to_module.get(t).map_or("?", String::as_str);
        *counts.entry(module).or_default() += 1;
    }
    counts.iter().map(|(m, n)| format!("{m} {n}")).collect::<Vec<_>>().join(", ")
}

/// Run the command. `args` are the words after `subset`.
///
/// # Errors
///
/// The sentence that says what is wrong: an unknown command or subset, a leak, lists that do not fit together.
pub fn handle_subset_command(api_data: &ApiData, args: &[&str]) -> Result<()> {
    let subsets = subsets_of(api_data)?;
    match args {
        ["list"] => list(api_data, &subsets),
        ["check"] => check(api_data, &subsets, None),
        ["check", which] => check(api_data, &subsets, Some(*which)),
        ["print", name, rest @ ..] => print(api_data, &subsets, name, rest),
        _ => bail!("{USAGE}"),
    }
}

fn list(api_data: &ApiData, subsets: &IndexMap<String, SubsetData>) -> Result<()> {
    if subsets.is_empty() {
        println!("api.json has no subsets");
        return Ok(());
    }
    let ir = build_ir_from_api(api_data)?;
    println!("{:10} {:14} {:16} {:>5} {:>7} {:>6} {:>5}  {:18}  status", "subset", "library", "modules", "own", "foreign", "fns", "main", "abi hash");
    for (name, spec) in subsets {
        match subset_ir(&ir, name, spec) {
            Ok(s) => println!(
                "{:10} {:14} {:16} {:5} {:7} {:6} {:5}  {:18}  ok",
                name,
                spec.library,
                spec.modules.join(","),
                s.own_types.len(),
                s.foreign_types.len(),
                s.ir.functions.len(),
                s.main_only.len(),
                hex_literal(s.abi_hash)
            ),
            Err(e) => println!("{:10} {:14} {:16} {:>5} {:>7} {:>6} {:>5}  {:18}  FAIL: {}", name, spec.library, spec.modules.join(","), "-", "-", "-", "-", "-", first_line(&e.to_string())),
        }
    }
    Ok(())
}

fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or("")
}

fn check(api_data: &ApiData, subsets: &IndexMap<String, SubsetData>, which: Option<&str>) -> Result<()> {
    let chosen = selected(subsets, which)?;
    let ir = build_ir_from_api(api_data)?;
    let mut failures = 0usize;
    for problem in check_set(subsets) {
        failures += 1;
        eprintln!("[FAIL] {problem}");
    }
    for (name, spec) in chosen {
        match subset_ir(&ir, name, spec) {
            Ok(s) => println!(
                "[OK] {name}: library {}, {} own + {} foreign types, {} functions, {} left to the main library, {} functions of foreign types left out, abi hash {}",
                spec.library,
                s.own_types.len(),
                s.foreign_types.len(),
                s.ir.functions.len(),
                s.main_only.len(),
                s.foreign_functions_left_out.len(),
                hex_literal(s.abi_hash)
            ),
            Err(e) => {
                failures += 1;
                eprintln!("[FAIL] {name}: {e}");
            }
        }
    }
    if failures > 0 {
        bail!("subset check: {failures} problem(s)");
    }
    Ok(())
}

fn print(api_data: &ApiData, subsets: &IndexMap<String, SubsetData>, name: &str, rest: &[&str]) -> Result<()> {
    let chosen = selected(subsets, Some(name))?;
    let (name, spec) = chosen[0];
    let ir = build_ir_from_api(api_data)?;
    let subset = subset_ir(&ir, name, spec)?;
    match rest {
        [] => print_summary(&ir, &subset, spec),
        ["--types"] => {
            for t in subset.types() {
                let role = if subset.own_types.contains(&t) { "own    " } else { "foreign" };
                println!("{role} {:10} {t}", subset.ir.type_to_module.get(&t).map_or("?", String::as_str));
            }
        }
        ["--functions"] => {
            for f in &subset.ir.functions {
                println!("{}", f.c_name);
            }
            for m in &subset.main_only {
                println!("main only: {m}");
            }
            for f in &subset.foreign_functions_left_out {
                println!("left out (not inside the closure): {f}");
            }
        }
        ["--json"] => {
            let value = serde_json::json!({
                "name": subset.name,
                "library": subset.library,
                "abi_hash": hex_literal(subset.abi_hash),
                "modules": spec.modules,
                "own_types": subset.own_types,
                "foreign_types": subset.foreign_types,
                "functions": subset.ir.functions.iter().map(|f| f.c_name.clone()).collect::<Vec<_>>(),
                "main_only": subset.main_only,
                "foreign_functions_left_out": subset.foreign_functions_left_out,
            });
            println!("{}", serde_json::to_string_pretty(&value)?);
        }
        other => bail!("print does not know `{}`; {USAGE}", other.join(" ")),
    }
    Ok(())
}

fn print_summary(full: &CodegenIR, subset: &Subset, spec: &SubsetData) {
    println!("subset {} (library {})", subset.name, subset.library);
    for line in &spec.doc {
        println!("  {line}");
    }
    println!("modules      {}", spec.modules.join(", "));
    if !spec.types.is_empty() {
        println!("types        {}", spec.types.join(", "));
    }
    println!("base types   {}", spec.base_types.join(", "));
    println!("abi hash     {}", hex_literal(subset.abi_hash));
    println!(
        "types        {} own ({}), {} foreign ({}), of {} in api.json",
        subset.own_types.len(),
        by_module(subset, &subset.own_types),
        subset.foreign_types.len(),
        by_module(subset, &subset.foreign_types),
        full.structs.len() + full.enums.len() + full.type_aliases.len() + full.callback_typedefs.len()
    );
    println!("functions    {} of {} in api.json", subset.ir.functions.len(), full.functions.len());
    for m in &subset.main_only {
        println!("main only    {m}");
    }
    println!("left out     {} functions of foreign types (`print --functions` lists them)", subset.foreign_functions_left_out.len());
    println!("budget       {:?}", spec.size_budget_bytes);
}
