use std::{collections::BTreeMap, fs, path::Path};

use anyhow::{Context, Result};
use indexmap::IndexMap;
use serde_derive::{Deserialize, Serialize};

use crate::api::{
    ApiData, CallbackDefinition, ClassData, ConstantData, EnumVariantData, FieldData, FunctionData,
    ModuleData, ReturnTypeData, TypeAliasInfo, VersionData,
};

// Source code parsing and retrieval modules
pub mod fallback;
pub mod index;
pub mod locatesource;
pub mod parser;

/// Patch file structure - allows selective updates to api.json
#[derive(Debug, Serialize, Deserialize, Clone, Default)]
pub struct ApiPatch {
    /// Patches for specific versions
    #[serde(default)]
    pub versions: BTreeMap<String, VersionPatch>,
}

#[derive(Debug, Serialize, Deserialize, Clone, Default)]
pub struct VersionPatch {
    /// Patches for specific modules
    #[serde(default)]
    pub modules: BTreeMap<String, ModulePatch>,
}

#[derive(Debug, Serialize, Deserialize, Clone, Default)]
pub struct ModulePatch {
    /// Module-level documentation
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doc: Option<Vec<String>>,
    /// Patches for specific classes
    #[serde(default)]
    pub classes: BTreeMap<String, ClassPatch>,
}

/// Patch for a single class - all fields optional, allowing complete item modification
#[derive(Debug, Serialize, Deserialize, Clone, Default)]
pub struct ClassPatch {
    /// If true, remove this class entirely from the API
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remove: Option<bool>,
    /// Move this class to a different module (creates target module if needed)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub move_to_module: Option<String>,
    /// Update external import path
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external: Option<String>,
    /// Update documentation (multi-line array)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doc: Option<Vec<String>>,
    /// Update derive attributes (replaces existing if add_derive is false/None)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub derive: Option<Vec<String>>,
    /// If true, merge derive attributes instead of replacing
    #[serde(skip_serializing_if = "Option::is_none")]
    pub add_derive: Option<bool>,
    /// Derives to remove from existing list
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remove_derive: Option<Vec<String>>,
    /// Update is_boxed_object flag
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_boxed_object: Option<bool>,
    /// Traits with manual `impl Trait for Type` blocks (e.g., ["Clone", "Drop"])
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom_impls: Option<Vec<String>>,
    /// If true, merge custom_impls instead of replacing
    #[serde(skip_serializing_if = "Option::is_none")]
    pub add_custom_impls: Option<bool>,
    /// Custom impls to remove from existing list
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remove_custom_impls: Option<Vec<String>>,
    // DEPRECATED: Use custom_impls: ["Clone"] instead
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clone: Option<bool>,
    // DEPRECATED: Use custom_impls: ["Drop"] instead
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom_destructor: Option<bool>,
    /// Update serde attribute
    #[serde(skip_serializing_if = "Option::is_none")]
    pub serde: Option<String>,
    /// Update repr attribute
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repr: Option<String>,
    /// Update const value type
    #[serde(rename = "const", skip_serializing_if = "Option::is_none")]
    pub const_value_type: Option<String>,
    /// Patch or replace constants
    #[serde(skip_serializing_if = "Option::is_none")]
    pub constants: Option<Vec<IndexMap<String, ConstantData>>>,
    /// Patch or replace struct fields
    #[serde(skip_serializing_if = "Option::is_none")]
    pub struct_fields: Option<Vec<IndexMap<String, FieldData>>>,
    /// If true, merge struct_fields instead of replacing
    #[serde(skip_serializing_if = "Option::is_none")]
    pub add_struct_fields: Option<bool>,
    /// Patch or replace enum fields
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enum_fields: Option<Vec<IndexMap<String, EnumVariantData>>>,
    /// If true, merge enum_fields instead of replacing
    #[serde(skip_serializing_if = "Option::is_none")]
    pub add_enum_fields: Option<bool>,
    /// Generic type parameters (e.g., ["T"] for PhysicalPosition<T>)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub generic_params: Option<Vec<String>>,
    /// Type alias information (for generic type instantiations)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub type_alias: Option<TypeAliasInfo>,
    /// Patch or replace callback typedef
    #[serde(skip_serializing_if = "Option::is_none")]
    pub callback_typedef: Option<CallbackDefinition>,
    /// Patch or replace constructors
    #[serde(skip_serializing_if = "Option::is_none")]
    pub constructors: Option<IndexMap<String, FunctionData>>,
    /// If true, merge constructors instead of replacing
    #[serde(skip_serializing_if = "Option::is_none")]
    pub add_constructors: Option<bool>,
    /// Patch or replace functions
    #[serde(skip_serializing_if = "Option::is_none")]
    pub functions: Option<IndexMap<String, FunctionData>>,
    /// If true, merge functions instead of replacing
    #[serde(skip_serializing_if = "Option::is_none")]
    pub add_functions: Option<bool>,
    /// Functions to remove by name
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remove_functions: Option<Vec<String>>,
    /// Constructors to remove by name
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remove_constructors: Option<Vec<String>>,
    /// For Vec types: the element type (e.g., "StringPair" for StringPairVec)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vec_element_type: Option<String>,
    /// Per-field documentation updates (`[]` clears existing doc)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field_docs: Option<BTreeMap<String, Vec<String>>>,
    /// Per-variant documentation updates (`[]` clears existing doc)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant_docs: Option<BTreeMap<String, Vec<String>>>,
    /// Per-constructor documentation updates (`[]` clears existing doc)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub constructor_docs: Option<BTreeMap<String, Vec<String>>>,
    /// Per-constructor argument documentation updates (`ctor_name` -> `arg_name` -> lines, `[]` clears)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub constructor_arg_docs: Option<BTreeMap<String, BTreeMap<String, Vec<String>>>>,
    /// Per-constructor return-type documentation updates (`[]` clears existing doc)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub constructor_return_docs: Option<BTreeMap<String, Vec<String>>>,
    /// Per-function documentation updates (`[]` clears existing doc)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub function_docs: Option<BTreeMap<String, Vec<String>>>,
    /// Per-function argument documentation updates (`fn_name` -> `arg_name` -> lines, `[]` clears)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub function_arg_docs: Option<BTreeMap<String, BTreeMap<String, Vec<String>>>>,
    /// Per-function return-type documentation updates (`[]` clears existing doc)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub function_return_docs: Option<BTreeMap<String, Vec<String>>>,
    /// Per-callback_typedef argument documentation updates (`arg_index` -> lines)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub callback_arg_docs: Option<BTreeMap<usize, Vec<String>>>,
    /// callback_typedef return documentation update (`[]` clears existing doc)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub callback_return_doc: Option<Vec<String>>,
    /// Add note about patch application
    #[serde(skip)]
    pub _patched: bool,
}

impl ClassPatch {
    /// Check if this patch only contains external path changes
    /// These are the safest patches to apply automatically
    pub fn is_path_only(&self) -> bool {
        self.external.is_some()
            && self.remove.is_none()
            && self.doc.is_none()
            && self.derive.is_none()
            && self.is_boxed_object.is_none()
            && self.custom_impls.is_none()
            && self.clone.is_none()
            && self.custom_destructor.is_none()
            && self.serde.is_none()
            && self.repr.is_none()
            && self.const_value_type.is_none()
            && self.constants.is_none()
            && self.struct_fields.is_none()
            && self.enum_fields.is_none()
            && self.generic_params.is_none()
            && self.type_alias.is_none()
            && self.callback_typedef.is_none()
            && self.constructors.is_none()
            && self.functions.is_none()
            && self.move_to_module.is_none()
            && !self.has_removals()
    }

    /// Whether the patch removes entries of the class (functions,
    /// constructors, derives, custom impls).
    pub fn has_removals(&self) -> bool {
        self.remove_functions.is_some()
            || self.remove_constructors.is_some()
            || self.remove_derive.is_some()
            || self.remove_custom_impls.is_some()
    }

    /// Whether the patch only removes entries: applied to a class the module
    /// does not have, it has nothing to do (it never creates the class).
    pub fn removes_only(&self) -> bool {
        self.has_removals() && self.carries_nothing_but_removals()
    }

    /// Check if this patch is a removal patch
    pub fn is_removal(&self) -> bool {
        self.remove == Some(true)
    }

    /// Check if this patch is a module move patch
    pub fn is_move(&self) -> bool {
        self.move_to_module.is_some()
    }

    /// Check if this patch is completely empty (no fields set). The `remove_*`
    /// lists count: a move patch that also removes functions was applied as
    /// "empty" after the move and lost its removals (AUTOFIX6).
    pub fn is_empty(&self) -> bool {
        !self.has_removals() && self.carries_nothing_but_removals()
    }

    /// No field set but the `remove_*` lists (and the merge flags, which only
    /// say how a set field is applied).
    fn carries_nothing_but_removals(&self) -> bool {
        self.remove.is_none()
            && self.move_to_module.is_none()
            && self.external.is_none()
            && self.doc.is_none()
            && self.derive.is_none()
            && self.is_boxed_object.is_none()
            && self.custom_impls.is_none()
            && self.clone.is_none()
            && self.custom_destructor.is_none()
            && self.serde.is_none()
            && self.repr.is_none()
            && self.const_value_type.is_none()
            && self.constants.is_none()
            && self.struct_fields.is_none()
            && self.enum_fields.is_none()
            && self.generic_params.is_none()
            && self.type_alias.is_none()
            && self.callback_typedef.is_none()
            && self.constructors.is_none()
            && self.functions.is_none()
            && self.field_docs.is_none()
            && self.variant_docs.is_none()
            && self.constructor_docs.is_none()
            && self.constructor_arg_docs.is_none()
            && self.constructor_return_docs.is_none()
            && self.function_docs.is_none()
            && self.function_arg_docs.is_none()
            && self.function_return_docs.is_none()
            && self.callback_arg_docs.is_none()
            && self.callback_return_doc.is_none()
    }
}

impl ApiPatch {
    /// Load patch from file - supports both AutofixPatch and legacy ApiPatch formats
    pub fn from_file(path: &Path) -> Result<Self> {
        Self::from_file_with_context(path, None)
    }

    /// Load patch from file, using existing API data to resolve module names
    pub fn from_file_with_context(
        path: &Path,
        existing_api: Option<&crate::api::ApiData>,
    ) -> Result<Self> {
        let content = fs::read_to_string(path)
            .with_context(|| format!("Failed to read patch file: {}", path.display()))?;

        // Try parsing as AutofixPatch first (new format)
        if let Ok(autofix_patch) =
            serde_json::from_str::<crate::autofix::patch_format::AutofixPatch>(&content)
        {
            return Ok(autofix_patch.to_api_patch_with_context(existing_api));
        }

        // Fall back to legacy ApiPatch format
        serde_json::from_str(&content)
            .with_context(|| format!("Failed to parse patch file: {}", path.display()))
    }

    /// Load all patches from a directory
    pub fn from_directory(dir_path: &Path) -> Result<Vec<(String, Self)>> {
        Self::from_directory_with_context(dir_path, None)
    }

    /// Load all patches from a directory, using existing API data for module resolution
    pub fn from_directory_with_context(
        dir_path: &Path,
        existing_api: Option<&crate::api::ApiData>,
    ) -> Result<Vec<(String, Self)>> {
        if !dir_path.is_dir() {
            anyhow::bail!("Not a directory: {}", dir_path.display());
        }

        let mut patches = Vec::new();

        for entry in fs::read_dir(dir_path)
            .with_context(|| format!("Failed to read directory: {}", dir_path.display()))?
        {
            let entry = entry?;
            let path = entry.path();

            // Process both .patch and .patch.json files
            let is_patch_file = path
                .file_name()
                .and_then(|s| s.to_str())
                .map(|s| s.ends_with(".patch") || s.ends_with(".patch.json"))
                .unwrap_or(false);

            if is_patch_file {
                let filename = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("unknown")
                    .to_string();

                match Self::from_file_with_context(&path, existing_api) {
                    Ok(patch) => patches.push((filename, patch)),
                    Err(e) => {
                        eprintln!("[WARN]  Failed to load {}: {}", filename, e);
                    }
                }
            }
        }

        // File-name order, not the file system's: the scan numbers its
        // patches (`0001_...`) for it, and a pending `add_*` goes before a
        // later `remove_*` of the same entry.
        patches.sort_by(|a, b| a.0.cmp(&b.0));

        Ok(patches)
    }

    /// Apply patch to API data
    /// Returns (patches_applied, errors) - errors are collected but don't stop processing
    pub fn apply(&self, api_data: &mut ApiData) -> Result<(usize, Vec<String>)> {
        let mut patches_applied = 0;
        let mut all_errors = Vec::new();

        for (version_name, version_patch) in &self.versions {
            if let Some(version_data) = api_data.0.get_mut(version_name) {
                let result = apply_version_patch(version_data, version_patch);
                patches_applied += result.patches_applied;
                all_errors.extend(result.errors);
            } else {
                all_errors.push(format!("Version '{}' not found in API data", version_name));
            }
        }

        Ok((patches_applied, all_errors))
    }

    /// Check if this patch only contains path-only changes
    /// Returns true if ALL classes in this patch only change external paths
    pub fn is_path_only(&self) -> bool {
        for version_patch in self.versions.values() {
            for module_patch in version_patch.modules.values() {
                for class_patch in module_patch.classes.values() {
                    if !class_patch.is_path_only() {
                        return false;
                    }
                }
            }
        }
        true
    }
}

/// Statistics about patch application
#[derive(Debug, Default)]
pub struct PatchStats {
    pub total_patches: usize,
    pub successful: usize,
    pub failed: usize,
    pub total_changes: usize,
    pub failed_patches: Vec<(String, String)>, // (filename, error) - complete failures
    pub patch_errors: Vec<(String, String)>,   /* (filename, error) - partial failures (module
                                                * not found, etc.) */
}

impl PatchStats {
    /// Returns true if there were any errors (failed patches or patch errors)
    pub fn has_errors(&self) -> bool {
        self.failed > 0 || !self.patch_errors.is_empty()
    }

    pub fn print_summary(&self) {
        println!("\nPatch Summary\n");

        println!("Statistics:");
        println!("  Total patch files: {}", self.total_patches);
        println!("  Successfully applied: {}", self.successful);
        println!("  Failed: {}", self.failed);
        println!("  Total changes made: {}", self.total_changes);

        if !self.failed_patches.is_empty() {
            println!("\nFailed patches:");
            for (filename, error) in &self.failed_patches {
                println!("  - {}: {}", filename, error);
            }
        }

        if !self.patch_errors.is_empty() {
            println!("\nPatch errors ({} total):", self.patch_errors.len());
            for (filename, error) in &self.patch_errors {
                println!("  - {}: {}", filename, error);
            }
        }

        if !self.has_errors() {
            println!("\nAll patches applied successfully.");
        } else {
            println!("\nERROR: Some patches had errors");
        }
    }
}

/// Apply patches from a directory
pub fn apply_patches_from_directory(api_data: &mut ApiData, dir_path: &Path) -> Result<PatchStats> {
    let patches = ApiPatch::from_directory_with_context(dir_path, Some(api_data))?;

    let mut stats = PatchStats {
        total_patches: patches.len(),
        ..Default::default()
    };

    if patches.is_empty() {
        println!("[INFO]  No patch files found in {}", dir_path.display());
        return Ok(stats);
    }

    println!("[FIX] Applying {} patch files...\n", patches.len());

    for (filename, patch) in &patches {
        let filename = filename.clone();
        print!("  Applying {}... ", filename);

        match patch.apply(api_data) {
            Ok((count, errors)) => {
                if errors.is_empty() {
                    println!("[OK] ({} changes)", count);
                    stats.successful += 1;
                } else {
                    // Patch had some changes but also errors
                    if count > 0 {
                        println!("WARN:  ({} changes, {} errors)", count, errors.len());
                        stats.successful += 1;
                    } else {
                        println!("ERROR: ({} errors)", errors.len());
                        stats.failed += 1;
                    }
                    for error in errors {
                        stats.patch_errors.push((filename.clone(), error));
                    }
                }
                stats.total_changes += count;
            }
            Err(e) => {
                println!("ERROR:");
                stats.failed += 1;
                stats.failed_patches.push((filename, e.to_string()));
            }
        }
    }

    // A patch that reported "[OK]" but whose functions a later patch of the
    // round dropped is an error too
    for (filename, entry) in dropped_entries(&patches, api_data) {
        println!("  [dropped] {}: {}", filename, entry);
        stats.patch_errors.push((
            filename,
            format!("{entry} was written but is not in api.json after the round (a later patch dropped it)"),
        ));
    }

    Ok(stats)
}

/// The functions and constructors the patches of one round write that the
/// final api.json does not have, as `(file name, "Class.name")`: dropped by a
/// later patch of the round (a replace-mode map). A later removal of the
/// entry or its whole class is not a drop.
pub fn dropped_entries(patches: &[(String, ApiPatch)], api_data: &ApiData) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (i, (filename, patch)) in patches.iter().enumerate() {
        for (version, version_patch) in &patch.versions {
            for module_patch in version_patch.modules.values() {
                for (class, cp) in &module_patch.classes {
                    if cp.is_removal() {
                        continue;
                    }
                    let written = [(&cp.functions, false), (&cp.constructors, true)];
                    for (map, constructor) in written {
                        for name in map.iter().flat_map(|entries| entries.keys()) {
                            let entry = EntryRef {
                                version: version.as_str(),
                                class: class.as_str(),
                                name: name.as_str(),
                                constructor,
                            };
                            if !entry.removed_after(patches, i) && !entry.is_in(api_data) {
                                out.push((filename.clone(), format!("{class}.{name}")));
                            }
                        }
                    }
                }
            }
        }
    }
    out
}

/// A function (constructor) of a class, as a patch names it.
struct EntryRef<'a> {
    version: &'a str,
    class: &'a str,
    name: &'a str,
    constructor: bool,
}

impl EntryRef<'_> {
    /// Whether a patch after the `after`-th removes the entry or its class.
    fn removed_after(&self, patches: &[(String, ApiPatch)], after: usize) -> bool {
        patches.iter().skip(after + 1).any(|(_, patch)| {
            let Some(version) = patch.versions.get(self.version) else {
                return false;
            };
            version
                .modules
                .values()
                .filter_map(|m| m.classes.get(self.class))
                .any(|later| {
                    let list = if self.constructor {
                        &later.remove_constructors
                    } else {
                        &later.remove_functions
                    };
                    later.is_removal()
                        || list
                            .iter()
                            .flatten()
                            .any(|n| n.as_str() == self.name || n.as_str() == "*")
                })
        })
    }

    /// Whether api.json has the entry, in any module (a later patch may
    /// have moved the class).
    fn is_in(&self, api_data: &ApiData) -> bool {
        let Some(version) = api_data.0.get(self.version) else {
            return false;
        };
        version
            .api
            .values()
            .filter_map(|m| m.classes.get(self.class))
            .any(|c| {
                let map = if self.constructor {
                    &c.constructors
                } else {
                    &c.functions
                };
                map.as_ref()
                    .is_some_and(|entries| entries.contains_key(self.name))
            })
    }
}

/// Explain what patches in a directory will do without applying them
pub fn explain_patches(dir_path: &Path) -> Result<()> {
    let patches = ApiPatch::from_directory(dir_path)?;

    if patches.is_empty() {
        println!("No patch files found in {}", dir_path.display());
        return Ok(());
    }

    println!("Patch Explanation\n");

    // Categorize patches
    let mut path_only_patches = Vec::new();
    let mut structural_patches = Vec::new();

    for (filename, patch) in patches {
        if patch.is_path_only() {
            path_only_patches.push((filename, patch));
        } else {
            structural_patches.push((filename, patch));
        }
    }

    println!("Summary:");
    println!(
        "  Total patches: {}",
        path_only_patches.len() + structural_patches.len()
    );
    println!(
        "  Path-only patches: {} (safe to apply)",
        path_only_patches.len()
    );
    println!(
        "  Structural patches: {} (need review)",
        structural_patches.len()
    );

    // Show path-only patches
    if !path_only_patches.is_empty() {
        println!("\n[FIX] PATH-ONLY patches ({})", path_only_patches.len());
        println!(
            "   These patches only update external paths and are safe to apply automatically.\n"
        );

        for (filename, patch) in path_only_patches.iter().take(10) {
            for (version_name, version_patch) in &patch.versions {
                for (module_name, module_patch) in &version_patch.modules {
                    for (class_name, class_patch) in &module_patch.classes {
                        if let Some(external) = &class_patch.external {
                            println!("  ┌─ {}", filename);
                            println!("  │  = note: need to update path to '{}'", external);
                            println!("  │");
                        }
                    }
                }
            }
        }

        if path_only_patches.len() > 10 {
            println!(
                "  ... and {} more path-only patches",
                path_only_patches.len() - 10
            );
        }
    }

    // Show structural patches
    if !structural_patches.is_empty() {
        println!(
            "\n[build]  structural patches ({})",
            structural_patches.len()
        );
        println!("   These patches add new types or modify structures.\n");

        for (filename, patch) in structural_patches.iter().take(10) {
            for (version_name, version_patch) in &patch.versions {
                for (module_name, module_patch) in &version_patch.modules {
                    for (class_name, class_patch) in &module_patch.classes {
                        println!("  ┌─ {}", filename);

                        let mut reasons = Vec::new();

                        if let Some(external) = &class_patch.external {
                            reasons.push(format!("external path: {}", external));
                        }

                        if class_patch.struct_fields.is_some() {
                            reasons.push("add struct fields".to_string());
                        }
                        if class_patch.enum_fields.is_some() {
                            reasons.push("add enum variants".to_string());
                        }
                        if class_patch.functions.is_some() {
                            reasons.push("add functions".to_string());
                        }
                        if class_patch.constructors.is_some() {
                            reasons.push("add constructors".to_string());
                        }
                        if class_patch.callback_typedef.is_some() {
                            reasons.push("add callback typedef".to_string());
                        }

                        if !reasons.is_empty() {
                            for (i, reason) in reasons.iter().enumerate() {
                                if i == 0 {
                                    println!("  │  = note: {}", reason);
                                } else {
                                    println!("  │          {}", reason);
                                }
                            }
                        }

                        println!("  │");
                    }
                }
            }
        }

        if structural_patches.len() > 10 {
            println!(
                "  ... and {} more structural patches",
                structural_patches.len() - 10
            );
        }
    }

    println!("\n[TIP] next steps:");
    if !path_only_patches.is_empty() {
        println!(
            "  1. Apply safe patches: azul-doc patch safe {}",
            dir_path.display()
        );
    }
    if !structural_patches.is_empty() {
        println!("  2. Review structural patches in: {}", dir_path.display());
        println!(
            "  3. Apply all patches: azul-doc patch {}",
            dir_path.display()
        );
    }

    Ok(())
}

/// Remove duplicate types from api.json, keeping only the one in the "correct" module
/// Uses determine_module to figure out where each type should be
/// Returns the number of duplicates removed
pub fn remove_duplicate_types(api_data: &mut ApiData) -> usize {
    use std::collections::BTreeMap;

    use crate::autofix::module_map::determine_module;

    let mut removed = 0;

    for version_data in api_data.0.values_mut() {
        // First pass: collect all locations for each type name
        let mut type_locations: BTreeMap<String, Vec<String>> = BTreeMap::new();

        for (module_name, module_data) in &version_data.api {
            for class_name in module_data.classes.keys() {
                type_locations
                    .entry(class_name.clone())
                    .or_default()
                    .push(module_name.clone());
            }
        }

        // Second pass: for types that exist in multiple modules, remove from wrong modules
        for (class_name, modules) in type_locations {
            if modules.len() <= 1 {
                continue; // No duplicate
            }

            // Determine the correct module for this type
            let (correct_module, _) = determine_module(&class_name);

            // Remove from all modules except the correct one
            for module_name in &modules {
                if *module_name != correct_module {
                    if let Some(module_data) = version_data.api.get_mut(module_name) {
                        if module_data.classes.shift_remove(&class_name).is_some() {
                            println!(
                                "  [dedup] Removed duplicate {} from '{}' (correct: '{}')",
                                class_name, module_name, correct_module
                            );
                            removed += 1;
                        }
                    }
                }
            }
        }
    }

    removed
}

/// Apply only path-only patches from a directory and delete them
/// This is a safe operation that only updates external paths
/// Returns statistics about applied patches
pub fn apply_path_only_patches(api_data: &mut ApiData, dir_path: &Path) -> Result<PatchStats> {
    let patches = ApiPatch::from_directory(dir_path)?;

    let mut stats = PatchStats {
        total_patches: patches.len(),
        ..Default::default()
    };

    if patches.is_empty() {
        println!("[INFO]  No patch files found in {}", dir_path.display());
        return Ok(stats);
    }

    // First pass: identify path-only patches
    let mut path_only_patches = Vec::new();
    let mut other_patches = Vec::new();

    for (filename, patch) in patches {
        if patch.is_path_only() {
            path_only_patches.push((filename, patch));
        } else {
            other_patches.push(filename);
        }
    }

    if path_only_patches.is_empty() {
        println!(
            "[INFO]  No path-only patches found in {}",
            dir_path.display()
        );
        println!(
            "   All {} patches contain structural changes",
            stats.total_patches
        );
        return Ok(stats);
    }

    println!(
        "[FIX] Found {} path-only patches (out of {} total)",
        path_only_patches.len(),
        stats.total_patches
    );
    println!("   These patches only update external paths and are safe to apply\n");

    // Apply path-only patches
    for (filename, patch) in &path_only_patches {
        print!("  Applying {}... ", filename);

        match patch.apply(api_data) {
            Ok((count, errors)) => {
                if errors.is_empty() {
                    println!("[OK] ({} changes)", count);
                    stats.successful += 1;
                } else {
                    if count > 0 {
                        println!("[WARN]  ({} changes, {} errors)", count, errors.len());
                        stats.successful += 1;
                    } else {
                        println!("ERROR: ({} errors)", errors.len());
                        stats.failed += 1;
                    }
                    for error in errors {
                        stats.patch_errors.push((filename.clone(), error));
                    }
                }
                stats.total_changes += count;
            }
            Err(e) => {
                println!("ERROR:");
                stats.failed += 1;
                stats.failed_patches.push((filename.clone(), e.to_string()));
            }
        }
    }

    // Delete successfully applied patches
    if stats.successful > 0 {
        println!(
            "\n[delete]  Deleting {} successfully applied patch files...",
            stats.successful
        );

        for (filename, _) in &path_only_patches {
            // Skip if this patch failed to apply
            if stats.failed_patches.iter().any(|(f, _)| f == filename) {
                continue;
            }

            let patch_path = dir_path.join(filename);
            if let Err(e) = fs::remove_file(&patch_path) {
                eprintln!("   [WARN]  Warning: Failed to delete {}: {}", filename, e);
            } else {
                println!("   [OK] Deleted {}", filename);
            }
        }
    }

    // Summary
    println!("\n[stats] Path-only patches summary:");
    println!("  Applied and deleted: {}", stats.successful);
    println!("  Failed: {}", stats.failed);
    println!("  Total changes made: {}", stats.total_changes);

    if !other_patches.is_empty() {
        println!("\n[DIR] Remaining patches with structural changes:");
        for filename in &other_patches {
            println!("  - {}", filename);
        }
        println!(
            "\n[TIP] Apply these manually with:  patch {}",
            dir_path.display()
        );
    }

    if stats.failed > 0 {
        println!("\nERROR: Failed patches:");
        for (filename, error) in &stats.failed_patches {
            println!("  - {}: {}", filename, error);
        }
    }

    // Post-process: Rename all Az* types to remove the Az prefix
    // This ensures no types in api.json have the Az prefix which would cause AzAz* in generated
    // code
    let renamed = normalize_az_prefixes(api_data);
    if renamed > 0 {
        println!("\n[FIX] Renamed {} types to remove Az prefix", renamed);
    }

    Ok(stats)
}

/// Helper to normalize a type name by removing Az prefix if present
fn normalize_type_name(name: &str) -> Option<String> {
    if name.starts_with("Az") && name.len() > 2 {
        let rest = &name[2..];
        if rest
            .chars()
            .next()
            .map(|c| c.is_uppercase())
            .unwrap_or(false)
        {
            return Some(rest.to_string());
        }
    }
    None
}

/// Rename all types with "Az" prefix to remove the prefix.
/// This prevents the code generator from creating "AzAz*" types.
/// Also normalizes type references in struct_fields, enum_fields, and vec_element_type.
pub fn normalize_az_prefixes(api_data: &mut ApiData) -> usize {
    let mut renamed_count = 0;

    for (_version_name, version_data) in api_data.0.iter_mut() {
        for (_module_name, module_data) in version_data.api.iter_mut() {
            // Collect types to rename (can't modify while iterating)
            let types_to_rename: Vec<(String, String)> = module_data
                .classes
                .keys()
                .filter_map(|name| normalize_type_name(name).map(|new| (name.clone(), new)))
                .collect();

            // Rename the types
            for (old_name, new_name) in types_to_rename {
                if !module_data.classes.contains_key(&new_name) {
                    if let Some(class_data) = module_data.classes.swap_remove(&old_name) {
                        println!("  [rename] {} -> {}", old_name, new_name);
                        module_data.classes.insert(new_name, class_data);
                        renamed_count += 1;
                    }
                } else {
                    // Target name already exists - just remove the Az* version
                    println!("  [remove] Duplicate {} (keeping {})", old_name, new_name);
                    module_data.classes.swap_remove(&old_name);
                    renamed_count += 1;
                }
            }

            // Normalize type references in struct_fields, enum_fields, and vec_element_type
            for (_class_name, class_data) in module_data.classes.iter_mut() {
                // Normalize struct_fields type references
                if let Some(ref mut fields) = class_data.struct_fields {
                    for field_map in fields.iter_mut() {
                        for (_field_name, field_data) in field_map.iter_mut() {
                            if let Some(normalized) = normalize_type_name(&field_data.r#type) {
                                field_data.r#type = normalized;
                                renamed_count += 1;
                            }
                        }
                    }
                }

                // Normalize enum_fields type references
                if let Some(ref mut variants) = class_data.enum_fields {
                    for variant_map in variants.iter_mut() {
                        for (_variant_name, variant_data) in variant_map.iter_mut() {
                            if let Some(ref mut ty) = variant_data.r#type {
                                if let Some(normalized) = normalize_type_name(ty) {
                                    *ty = normalized;
                                    renamed_count += 1;
                                }
                            }
                        }
                    }
                }

                // Normalize vec_element_type
                if let Some(ref mut vec_elem) = class_data.vec_element_type {
                    if let Some(normalized) = normalize_type_name(vec_elem) {
                        *vec_elem = normalized;
                        renamed_count += 1;
                    }
                }

                // Normalize callback_typedef argument and return types
                if let Some(ref mut callback) = class_data.callback_typedef {
                    for arg in &mut callback.fn_args {
                        if let Some(normalized) = normalize_type_name(&arg.r#type) {
                            arg.r#type = normalized;
                            renamed_count += 1;
                        }
                    }
                    if let Some(ref mut ret) = callback.returns {
                        if let Some(normalized) = normalize_type_name(&ret.r#type) {
                            ret.r#type = normalized;
                            renamed_count += 1;
                        }
                    }
                }

                // Normalize function argument and return types
                if let Some(ref mut functions) = class_data.functions {
                    for (_fn_name, fn_data) in functions.iter_mut() {
                        for arg_map in &mut fn_data.fn_args {
                            for (arg_name, arg_type) in arg_map.iter_mut() {
                                // Skip "self" which is not a type name
                                if arg_name != "self" {
                                    if let Some(normalized) = normalize_type_name(arg_type) {
                                        *arg_type = normalized;
                                        renamed_count += 1;
                                    }
                                }
                            }
                        }
                        if let Some(ref mut ret) = fn_data.returns {
                            if let Some(normalized) = normalize_type_name(&ret.r#type) {
                                ret.r#type = normalized;
                                renamed_count += 1;
                            }
                        }
                    }
                }

                // Normalize constructor argument and return types
                if let Some(ref mut constructors) = class_data.constructors {
                    for (_ctor_name, ctor_data) in constructors.iter_mut() {
                        for arg_map in &mut ctor_data.fn_args {
                            for (arg_name, arg_type) in arg_map.iter_mut() {
                                if arg_name != "self" {
                                    if let Some(normalized) = normalize_type_name(arg_type) {
                                        *arg_type = normalized;
                                        renamed_count += 1;
                                    }
                                }
                            }
                        }
                        if let Some(ref mut ret) = ctor_data.returns {
                            if let Some(normalized) = normalize_type_name(&ret.r#type) {
                                ret.r#type = normalized;
                                renamed_count += 1;
                            }
                        }
                    }
                }

                // Normalize vec_ref_element_type
                if let Some(ref mut vec_ref_elem) = class_data.vec_ref_element_type {
                    if let Some(normalized) = normalize_type_name(vec_ref_elem) {
                        *vec_ref_elem = normalized;
                        renamed_count += 1;
                    }
                }
            }
        }
    }

    renamed_count
}

/// Result of applying a patch, containing both success count and any errors
#[derive(Debug, Default)]
pub struct PatchResult {
    pub patches_applied: usize,
    pub errors: Vec<String>,
}

fn apply_version_patch(version_data: &mut VersionData, patch: &VersionPatch) -> PatchResult {
    let mut result = PatchResult::default();

    // First pass: collect all move operations
    let mut moves: Vec<(String, String, String, ClassPatch)> = Vec::new(); // (from_module,
                                                                           // class_name, to_module,
                                                                           // patch)

    for (module_name, module_patch) in &patch.modules {
        for (class_name, class_patch) in &module_patch.classes {
            if let Some(to_module) = &class_patch.move_to_module {
                moves.push((
                    module_name.clone(),
                    class_name.clone(),
                    to_module.clone(),
                    class_patch.clone(),
                ));
            }
        }
    }

    // Execute moves
    for (from_module, class_name, to_module, mut patch) in moves {
        // Remove move_to_module from patch so we don't process it again
        patch.move_to_module = None;

        // Try to find the class in the source module
        let class_data = if let Some(source_module) = version_data.api.get_mut(&from_module) {
            source_module.classes.shift_remove(&class_name)
        } else {
            None
        };

        if let Some(mut class_data) = class_data {
            // Apply any additional patches to the class
            if !patch.is_empty() {
                let _ = apply_class_patch(&mut class_data, &patch, &to_module, &class_name);
            }

            // Insert into target module (create if needed)
            let target_module = version_data
                .api
                .entry(to_module.clone())
                .or_insert_with(|| {
                    println!("  [ADD] Creating new module '{}' for move", to_module);
                    crate::api::ModuleData {
                        doc: None,
                        priority: None,
                        classes: indexmap::IndexMap::new(),
                    }
                });

            target_module.classes.insert(class_name.clone(), class_data);
            println!(
                "  [move] Moved class {} from '{}' to '{}'",
                class_name, from_module, to_module
            );
            result.patches_applied += 1;
        } else {
            result.errors.push(format!(
                "Cannot move class '{}' from module '{}' - not found",
                class_name, from_module
            ));
        }
    }

    for (module_name, module_patch) in &patch.modules {
        // Skip patches that only contain moves (already processed)
        let non_move_patches: ModulePatch = ModulePatch {
            doc: module_patch.doc.clone(),
            classes: module_patch
                .classes
                .iter()
                .filter(|(_, cp)| cp.move_to_module.is_none())
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        };

        if non_move_patches.doc.is_none() && non_move_patches.classes.is_empty() {
            continue;
        }

        if let Some(module_data) = version_data.api.get_mut(module_name) {
            match apply_module_patch(module_data, &non_move_patches, module_name) {
                Ok(count) => result.patches_applied += count,
                Err(e) => result.errors.push(e.to_string()),
            }
        } else {
            // Module doesn't exist - create it with the classes from the patch
            println!("  [ADD] Creating new module '{}' from patch", module_name);
            let mut new_module = crate::api::ModuleData {
                doc: None,
                priority: None,
                classes: indexmap::IndexMap::new(),
            };
            match apply_module_patch(&mut new_module, &non_move_patches, module_name) {
                Ok(count) => {
                    version_data.api.insert(module_name.clone(), new_module);
                    result.patches_applied += count;
                }
                Err(e) => result.errors.push(e.to_string()),
            }
        }
    }

    // Post-processing: remove duplicate types from "misc" module.
    // When the keyword mapping is updated and a type moves from "misc" to its
    // correct module, autofix creates a modify/add patch in the new module but
    // doesn't remove the old copy from "misc". Clean that up here.
    if let Some(misc_module) = version_data.api.get("misc") {
        let misc_classes: Vec<String> = misc_module.classes.keys().cloned().collect();
        let mut to_remove_from_misc = Vec::new();

        for class_name in &misc_classes {
            // Check if this class exists in any non-misc module
            for (mod_name, mod_data) in &version_data.api {
                if mod_name == "misc" {
                    continue;
                }
                if mod_data.classes.contains_key(class_name) {
                    to_remove_from_misc.push(class_name.clone());
                    break;
                }
            }
        }

        if !to_remove_from_misc.is_empty() {
            if let Some(misc_module) = version_data.api.get_mut("misc") {
                for class_name in &to_remove_from_misc {
                    misc_module.classes.shift_remove(class_name);
                    println!(
                        "  [dedup] Removed '{}' from 'misc' (exists in another module)",
                        class_name
                    );
                    result.patches_applied += 1;
                }
            }
        }
    }

    result
}

fn apply_module_patch(
    module_data: &mut ModuleData,
    patch: &ModulePatch,
    module_name: &str,
) -> Result<usize> {
    let mut patches_applied = 0;

    if let Some(doc) = &patch.doc {
        module_data.doc = if doc.is_empty() {
            None
        } else {
            Some(doc.clone())
        };
        patches_applied += 1;
    }

    for (class_name, class_patch) in &patch.classes {
        // Handle removal patches first
        if class_patch.is_removal() {
            if module_data.classes.shift_remove(class_name).is_some() {
                println!(
                    "  [remove] Removed class {}.{} from API",
                    module_name, class_name
                );
                patches_applied += 1;
            } else {
                eprintln!(
                    "Warning: Cannot remove class '{}' from module '{}' - not found",
                    class_name, module_name
                );
            }
            continue;
        }

        if let Some(class_data) = module_data.classes.get_mut(class_name) {
            // Update existing class
            patches_applied += apply_class_patch(class_data, class_patch, module_name, class_name)?;
        } else if class_patch.removes_only() {
            // Nothing to remove from a class the module does not have; a
            // removal never creates the class
            eprintln!(
                "Warning: Class '{}' not found in module '{}' - nothing to remove",
                class_name, module_name
            );
        } else {
            // Insert new class from patch
            if !class_patch.is_empty() {
                println!(
                    "  [ADD] Adding new class {}.{} from patch",
                    module_name, class_name
                );
                let new_class_data = class_patch_to_class_data(class_patch);
                module_data
                    .classes
                    .insert(class_name.clone(), new_class_data);
                patches_applied += 1;
            } else {
                eprintln!(
                    "Warning: Class '{}' not found in module '{}' and patch is empty",
                    class_name, module_name
                );
            }
        }
    }

    Ok(patches_applied)
}

fn apply_member_arg_docs(
    members: &mut Option<IndexMap<String, FunctionData>>,
    updates: &BTreeMap<String, BTreeMap<String, Vec<String>>>,
) -> usize {
    let Some(map) = members.as_mut() else {
        return 0;
    };
    let mut applied = 0;
    for (member_name, arg_updates) in updates {
        let Some(mdata) = map.get_mut(member_name) else {
            continue;
        };
        let mut merged = mdata.arg_docs.take().unwrap_or_default();
        for (arg_name, doc) in arg_updates {
            if doc.is_empty() {
                merged.shift_remove(arg_name);
            } else {
                merged.insert(arg_name.clone(), doc.clone());
            }
            applied += 1;
        }
        // Keep `arg_docs` ordered like `fn_args` so serialized `api.json` diffs stay stable.
        let mut ordered = IndexMap::new();
        for arg_map in &mdata.fn_args {
            for arg_name in arg_map.keys() {
                if let Some(doc) = merged.shift_remove(arg_name) {
                    ordered.insert(arg_name.clone(), doc);
                }
            }
        }
        for (k, v) in merged {
            ordered.insert(k, v);
        }
        mdata.arg_docs = if ordered.is_empty() {
            None
        } else {
            Some(ordered)
        };
    }
    applied
}

fn apply_member_return_docs(
    members: &mut Option<IndexMap<String, FunctionData>>,
    updates: &BTreeMap<String, Vec<String>>,
    implicit_return_type: Option<&str>,
) -> usize {
    let Some(map) = members.as_mut() else {
        return 0;
    };
    let mut applied = 0;
    for (member_name, rdoc) in updates {
        let Some(mdata) = map.get_mut(member_name) else {
            continue;
        };
        if let Some(ret) = &mut mdata.returns {
            ret.doc = if rdoc.is_empty() {
                None
            } else {
                Some(rdoc.clone())
            };
            applied += 1;
        } else if let Some(ret_type) = implicit_return_type {
            if !rdoc.is_empty() {
                mdata.returns = Some(ReturnTypeData {
                    r#type: ret_type.to_string(),
                    doc: Some(rdoc.clone()),
                });
                applied += 1;
            }
        }
    }
    applied
}

fn apply_class_patch(
    class_data: &mut ClassData,
    patch: &ClassPatch,
    module_name: &str,
    class_name: &str,
) -> Result<usize> {
    let mut patches_applied = 0;

    if let Some(new_external) = &patch.external {
        println!(
            "  [note] Patching {}.{}: external path",
            module_name, class_name
        );
        println!("     Old: {:?}", class_data.external);
        println!("     New: {}", new_external);
        class_data.external = Some(new_external.clone());
        patches_applied += 1;
    }

    if let Some(new_doc) = &patch.doc {
        println!(
            "  [note] Patching {}.{}: documentation",
            module_name, class_name
        );
        class_data.doc = if new_doc.is_empty() {
            None
        } else {
            Some(new_doc.clone())
        };
        patches_applied += 1;
    }

    if let Some(field_docs) = &patch.field_docs {
        if let Some(sf_maps) = &mut class_data.struct_fields {
            for (fname, fdoc) in field_docs {
                for sf_map in sf_maps.iter_mut() {
                    if let Some(fdata) = sf_map.get_mut(fname) {
                        fdata.doc = if fdoc.is_empty() {
                            None
                        } else {
                            Some(fdoc.clone())
                        };
                        patches_applied += 1;
                    }
                }
            }
        }
    }

    if let Some(variant_docs) = &patch.variant_docs {
        if let Some(ef_maps) = &mut class_data.enum_fields {
            for (vname, vdoc) in variant_docs {
                for ef_map in ef_maps.iter_mut() {
                    if let Some(vdata) = ef_map.get_mut(vname) {
                        vdata.doc = if vdoc.is_empty() {
                            None
                        } else {
                            Some(vdoc.clone())
                        };
                        patches_applied += 1;
                    }
                }
            }
        }
    }

    if let Some(ctor_docs) = &patch.constructor_docs {
        if let Some(ctors) = &mut class_data.constructors {
            for (cname, cdoc) in ctor_docs {
                if let Some(cdata) = ctors.get_mut(cname) {
                    cdata.doc = if cdoc.is_empty() {
                        None
                    } else {
                        Some(cdoc.clone())
                    };
                    patches_applied += 1;
                }
            }
        }
    }

    if let Some(ctor_arg_docs) = &patch.constructor_arg_docs {
        patches_applied += apply_member_arg_docs(&mut class_data.constructors, ctor_arg_docs);
    }

    if let Some(ctor_ret_docs) = &patch.constructor_return_docs {
        patches_applied +=
            apply_member_return_docs(&mut class_data.constructors, ctor_ret_docs, Some(class_name));
    }

    if let Some(fn_docs) = &patch.function_docs {
        if let Some(fns) = &mut class_data.functions {
            for (fname, fdoc) in fn_docs {
                if let Some(fdata) = fns.get_mut(fname) {
                    fdata.doc = if fdoc.is_empty() {
                        None
                    } else {
                        Some(fdoc.clone())
                    };
                    patches_applied += 1;
                }
            }
        }
    }

    if let Some(fn_arg_docs) = &patch.function_arg_docs {
        patches_applied += apply_member_arg_docs(&mut class_data.functions, fn_arg_docs);
    }

    if let Some(fn_ret_docs) = &patch.function_return_docs {
        patches_applied += apply_member_return_docs(&mut class_data.functions, fn_ret_docs, None);
    }

    if let Some(cb_arg_docs) = &patch.callback_arg_docs {
        if let Some(cb) = &mut class_data.callback_typedef {
            for (idx, adoc) in cb_arg_docs {
                if let Some(arg) = cb.fn_args.get_mut(*idx) {
                    arg.doc = if adoc.is_empty() {
                        None
                    } else {
                        Some(adoc.clone())
                    };
                    patches_applied += 1;
                }
            }
        }
    }

    if let Some(cb_ret_doc) = &patch.callback_return_doc {
        if let Some(cb) = &mut class_data.callback_typedef {
            if let Some(ret) = &mut cb.returns {
                ret.doc = if cb_ret_doc.is_empty() {
                    None
                } else {
                    Some(cb_ret_doc.clone())
                };
                patches_applied += 1;
            }
        }
    }

    if let Some(new_derive) = &patch.derive {
        // Check if this is an "add" operation (has add_derive flag or detected as addition)
        // If so, merge with existing derives instead of replacing
        if patch.add_derive.unwrap_or(false) {
            // Merge mode: add new derives to existing
            let mut existing_derives: Vec<String> = class_data.derive.clone().unwrap_or_default();
            for derive in new_derive {
                if !existing_derives.contains(derive) {
                    existing_derives.push(derive.clone());
                }
            }
            println!(
                "  [note] Patching {}.{}: derive attributes (merge)",
                module_name, class_name
            );
            println!("     Old: {:?}", class_data.derive);
            println!("     Adding: {:?}", new_derive);
            println!("     Result: {:?}", existing_derives);
            class_data.derive = Some(existing_derives);
        } else {
            // Replace mode: replace all derives
            println!(
                "  [note] Patching {}.{}: derive attributes",
                module_name, class_name
            );
            println!("     Old: {:?}", class_data.derive);
            println!("     New: {:?}", new_derive);
            class_data.derive = Some(new_derive.clone());
        }
        patches_applied += 1;
    }

    // Handle remove_derive separately (can be combined with add_derive)
    if let Some(derives_to_remove) = &patch.remove_derive {
        if let Some(existing_derives) = &class_data.derive {
            let new_derives: Vec<String> = existing_derives
                .iter()
                .filter(|d| !derives_to_remove.contains(d))
                .cloned()
                .collect();
            println!(
                "  [note] Patching {}.{}: derive attributes (remove)",
                module_name, class_name
            );
            println!("     Old: {:?}", class_data.derive);
            println!("     Removing: {:?}", derives_to_remove);
            println!("     Result: {:?}", new_derives);
            class_data.derive = if new_derives.is_empty() {
                None
            } else {
                Some(new_derives)
            };
            patches_applied += 1;
        }
    }

    if let Some(new_is_boxed) = patch.is_boxed_object {
        println!(
            "  [note] Patching {}.{}: is_boxed_object",
            module_name, class_name
        );
        println!("     Old: {}", class_data.is_boxed_object);
        println!("     New: {}", new_is_boxed);
        class_data.is_boxed_object = new_is_boxed;
        patches_applied += 1;
    }

    if let Some(new_clone) = patch.clone {
        println!("  [note] Patching {}.{}: clone", module_name, class_name);
        println!("     Old: {:?}", class_data.clone);
        println!("     New: {}", new_clone);
        class_data.clone = Some(new_clone);
        patches_applied += 1;
    }

    if let Some(new_custom_destructor) = patch.custom_destructor {
        println!(
            "  [note] Patching {}.{}: custom_destructor",
            module_name, class_name
        );
        println!("     Old: {:?}", class_data.custom_destructor);
        println!("     New: {}", new_custom_destructor);
        class_data.custom_destructor = Some(new_custom_destructor);
        patches_applied += 1;
    }

    if let Some(ref new_custom_impls) = patch.custom_impls {
        if patch.add_custom_impls == Some(true) {
            // Merge mode: add to existing custom_impls
            let mut existing_impls = class_data.custom_impls.clone().unwrap_or_default();
            for imp in new_custom_impls {
                if !existing_impls.contains(imp) {
                    existing_impls.push(imp.clone());
                }
            }
            existing_impls.sort();
            println!(
                "  [note] Patching {}.{}: custom_impls (merge)",
                module_name, class_name
            );
            println!("     Old: {:?}", class_data.custom_impls);
            println!("     Adding: {:?}", new_custom_impls);
            println!("     Result: {:?}", existing_impls);
            class_data.custom_impls = Some(existing_impls);
        } else {
            // Replace mode: replace all custom_impls
            println!(
                "  [note] Patching {}.{}: custom_impls",
                module_name, class_name
            );
            println!("     Old: {:?}", class_data.custom_impls);
            println!("     New: {:?}", new_custom_impls);
            class_data.custom_impls = Some(new_custom_impls.clone());
        }
        patches_applied += 1;
    }

    // Handle remove_custom_impls separately (can be combined with add_custom_impls)
    if let Some(impls_to_remove) = &patch.remove_custom_impls {
        if let Some(existing_impls) = &class_data.custom_impls {
            let new_impls: Vec<String> = existing_impls
                .iter()
                .filter(|i| !impls_to_remove.contains(i))
                .cloned()
                .collect();
            println!(
                "  [note] Patching {}.{}: custom_impls (remove)",
                module_name, class_name
            );
            println!("     Old: {:?}", class_data.custom_impls);
            println!("     Removing: {:?}", impls_to_remove);
            println!("     Result: {:?}", new_impls);
            class_data.custom_impls = if new_impls.is_empty() {
                None
            } else {
                Some(new_impls)
            };
            patches_applied += 1;
        }
    }

    if let Some(new_serde) = &patch.serde {
        println!("  [note] Patching {}.{}: serde", module_name, class_name);
        println!("     Old: {:?}", class_data.serde);
        println!("     New: {}", new_serde);
        class_data.serde = Some(new_serde.clone());
        patches_applied += 1;
    }

    if let Some(new_repr) = &patch.repr {
        println!("  [note] Patching {}.{}: repr", module_name, class_name);
        println!("     Old: {:?}", class_data.repr);
        println!("     New: {}", new_repr);
        class_data.repr = Some(new_repr.clone());
        patches_applied += 1;
    }

    if let Some(new_const_value_type) = &patch.const_value_type {
        println!(
            "  [note] Patching {}.{}: const value type",
            module_name, class_name
        );
        println!("     Old: {:?}", class_data.const_value_type);
        println!("     New: {}", new_const_value_type);
        class_data.const_value_type = Some(new_const_value_type.clone());
        patches_applied += 1;
    }

    if let Some(new_constants) = &patch.constants {
        println!(
            "  [note] Patching {}.{}: constants",
            module_name, class_name
        );
        class_data.constants = Some(new_constants.clone());
        patches_applied += 1;
    }

    if let Some(new_struct_fields) = &patch.struct_fields {
        // Check if this is a removal (empty vec)
        if new_struct_fields.is_empty() || new_struct_fields.iter().all(|m| m.is_empty()) {
            println!(
                "  [note] Patching {}.{}: struct_fields (remove - type changed to enum)",
                module_name, class_name
            );
            class_data.struct_fields = None;
        } else if patch.add_struct_fields.unwrap_or(false) {
            println!(
                "  [note] Patching {}.{}: struct_fields (merge)",
                module_name, class_name
            );
            // Merge new fields into existing fields
            if let Some(ref mut existing_fields) = class_data.struct_fields {
                // Flatten existing fields into a single IndexMap
                let mut merged: IndexMap<String, FieldData> = IndexMap::new();
                for field_map in existing_fields.iter() {
                    for (name, data) in field_map {
                        merged.insert(name.clone(), data.clone());
                    }
                }
                // Add/update new fields
                for field_map in new_struct_fields {
                    for (name, data) in field_map {
                        merged.insert(name.clone(), data.clone());
                    }
                }
                *existing_fields = vec![merged];
            } else {
                // No existing fields, just set the new ones
                class_data.struct_fields = Some(new_struct_fields.clone());
            }
        } else {
            println!(
                "  [note] Patching {}.{}: struct_fields (replace)",
                module_name, class_name
            );
            class_data.struct_fields = Some(new_struct_fields.clone());
        }
        patches_applied += 1;
    }

    if let Some(new_enum_fields) = &patch.enum_fields {
        // Check if this is a removal (empty vec)
        if new_enum_fields.is_empty() || new_enum_fields.iter().all(|m| m.is_empty()) {
            println!(
                "  [note] Patching {}.{}: enum_fields (remove - type changed to struct)",
                module_name, class_name
            );
            class_data.enum_fields = None;
        } else if patch.add_enum_fields.unwrap_or(false) {
            println!(
                "  [note] Patching {}.{}: enum_fields (merge)",
                module_name, class_name
            );
            // Merge new variants into existing variants
            if let Some(ref mut existing_fields) = class_data.enum_fields {
                // Flatten existing variants into a single IndexMap
                let mut merged: IndexMap<String, EnumVariantData> = IndexMap::new();
                for field_map in existing_fields.iter() {
                    for (name, data) in field_map {
                        merged.insert(name.clone(), data.clone());
                    }
                }
                // Add/update new variants
                for field_map in new_enum_fields {
                    for (name, data) in field_map {
                        merged.insert(name.clone(), data.clone());
                    }
                }
                *existing_fields = vec![merged];
            } else {
                // No existing fields, just set the new ones
                class_data.enum_fields = Some(new_enum_fields.clone());
            }
        } else {
            println!(
                "  [note] Patching {}.{}: enum_fields (replace)",
                module_name, class_name
            );
            class_data.enum_fields = Some(new_enum_fields.clone());
        }
        patches_applied += 1;
    }

    if let Some(new_callback_typedef) = &patch.callback_typedef {
        println!(
            "  [note] Patching {}.{}: callback_typedef",
            module_name, class_name
        );
        class_data.callback_typedef = Some(new_callback_typedef.clone());
        patches_applied += 1;
    }

    if let Some(new_constructors) = &patch.constructors {
        // Check if this is an "add" operation
        if patch.add_constructors.unwrap_or(false) {
            // Merge mode: add new constructors to existing
            let mut existing = class_data.constructors.clone().unwrap_or_default();
            for (name, data) in new_constructors {
                existing.insert(name.clone(), data.clone());
            }
            println!(
                "  [note] Patching {}.{}: constructors (merge)",
                module_name, class_name
            );
            class_data.constructors = Some(existing);
        } else {
            // Replace mode
            println!(
                "  [note] Patching {}.{}: constructors",
                module_name, class_name
            );
            class_data.constructors = Some(new_constructors.clone());
        }
        patches_applied += 1;
    }

    // Handle remove_constructors
    if let Some(constructors_to_remove) = &patch.remove_constructors {
        if let Some(existing_constructors) = &mut class_data.constructors {
            let count_before = existing_constructors.len();
            // Handle "*" wildcard to remove all constructors
            if constructors_to_remove.iter().any(|s| s == "*") {
                existing_constructors.clear();
            } else {
                for name in constructors_to_remove {
                    existing_constructors.shift_remove(name);
                }
            }
            let count_after = existing_constructors.len();
            if count_before != count_after {
                println!(
                    "  [note] Patching {}.{}: constructors (remove)",
                    module_name, class_name
                );
                println!("     Removing: {:?}", constructors_to_remove);
                println!("     Removed {} constructor(s)", count_before - count_after);
                if existing_constructors.is_empty() {
                    class_data.constructors = None;
                }
                patches_applied += 1;
            }
        }
    }

    if let Some(new_functions) = &patch.functions {
        // Check if this is an "add" operation
        if patch.add_functions.unwrap_or(false) {
            // Merge mode: add new functions to existing
            let mut existing = class_data.functions.clone().unwrap_or_default();
            for (name, data) in new_functions {
                existing.insert(name.clone(), data.clone());
            }
            println!(
                "  [note] Patching {}.{}: functions (merge)",
                module_name, class_name
            );
            class_data.functions = Some(existing);
        } else {
            // Replace mode
            println!(
                "  [note] Patching {}.{}: functions",
                module_name, class_name
            );
            class_data.functions = Some(new_functions.clone());
        }
        patches_applied += 1;
    }

    // Handle remove_functions
    if let Some(functions_to_remove) = &patch.remove_functions {
        if let Some(existing_functions) = &mut class_data.functions {
            let count_before = existing_functions.len();
            // Handle "*" wildcard to remove all functions
            if functions_to_remove.iter().any(|s| s == "*") {
                existing_functions.clear();
            } else {
                for name in functions_to_remove {
                    existing_functions.shift_remove(name);
                }
            }
            let count_after = existing_functions.len();
            if count_before != count_after {
                println!(
                    "  [note] Patching {}.{}: functions (remove)",
                    module_name, class_name
                );
                println!("     Removing: {:?}", functions_to_remove);
                println!("     Removed {} function(s)", count_before - count_after);
                if existing_functions.is_empty() {
                    class_data.functions = None;
                }
                patches_applied += 1;
            }
        }
    }

    if let Some(new_type_alias) = &patch.type_alias {
        println!(
            "  [note] Patching {}.{}: type_alias",
            module_name, class_name
        );
        println!("     Old: {:?}", class_data.type_alias);
        println!("     New: {:?}", new_type_alias);
        class_data.type_alias = Some(new_type_alias.clone());
        patches_applied += 1;
    }

    if let Some(new_generic_params) = &patch.generic_params {
        println!(
            "  [note] Patching {}.{}: generic_params",
            module_name, class_name
        );
        println!("     Old: {:?}", class_data.generic_params);
        println!("     New: {:?}", new_generic_params);
        class_data.generic_params = Some(new_generic_params.clone());
        patches_applied += 1;
    }

    Ok(patches_applied)
}

/// Convert a ClassPatch to ClassData for inserting new classes
fn class_patch_to_class_data(patch: &ClassPatch) -> ClassData {
    ClassData {
        doc: patch.doc.clone(),
        priority: None,
        external: patch.external.clone(),
        is_boxed_object: patch.is_boxed_object.unwrap_or(false),
        custom_impls: patch.custom_impls.clone(),
        clone: patch.clone,
        custom_destructor: patch.custom_destructor,
        derive: patch.derive.clone(),
        serde: patch.serde.clone(),
        const_value_type: patch.const_value_type.clone(),
        constants: patch.constants.clone(),
        struct_fields: patch.struct_fields.clone(),
        enum_fields: patch.enum_fields.clone(),
        callback_typedef: patch.callback_typedef.clone(),
        constructors: patch.constructors.clone(),
        functions: patch.functions.clone(),
        use_patches: None,
        repr: patch.repr.clone(),
        generic_params: patch.generic_params.clone(),
        type_alias: patch.type_alias.clone(),
        vec_ref_element_type: None,
        vec_ref_is_mut: false,
        vec_element_type: patch.vec_element_type.clone(),
    }
}

/// Print all external import paths for debugging/tracking
pub fn print_import_paths(api_data: &ApiData) {
    println!("\nAPI Import Paths:\n");

    for (version_name, version_data) in &api_data.0 {
        println!("Version: {}", version_name);

        for (module_name, module_data) in &version_data.api {
            for (class_name, class_data) in &module_data.classes {
                if let Some(external) = &class_data.external {
                    println!("  {} -> {}", class_name, external);
                } else {
                    println!("  {} -> (no external path)", class_name);
                }
            }
        }
        println!();
    }
}

/// Generate a patch template for a specific class
pub fn generate_patch_template(
    version: &str,
    module: &str,
    class: &str,
    new_external: &str,
) -> String {
    serde_json::to_string_pretty(&ApiPatch {
        versions: BTreeMap::from([(
            version.to_string(),
            VersionPatch {
                modules: BTreeMap::from([(
                    module.to_string(),
                    ModulePatch {
                        doc: None,
                        classes: BTreeMap::from([(
                            class.to_string(),
                            ClassPatch {
                                external: Some(new_external.to_string()),
                                ..Default::default()
                            },
                        )]),
                    },
                )]),
            },
        )]),
    })
    .unwrap_or_else(|_| "{}".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_patch_preserves_existing_fields() {
        // Create a test API with a class that has documentation and external path
        let mut api_data = ApiData(BTreeMap::from([(
            "1.0.0".to_string(),
            VersionData {
                apiversion: 1,
                git: "test".to_string(),
                date: "2025-01-01".to_string(),
                installation: Default::default(),
                package: None,
                examples: vec![],
                notes: vec![],
                apps: Default::default(),
                subsets: Default::default(),
                api: IndexMap::from([(
                    "test_module".to_string(),
                    ModuleData {
                        doc: Some(vec!["Test module".to_string()]),
                        priority: None,
                        classes: IndexMap::from([(
                            "TestClass".to_string(),
                            ClassData {
                                doc: Some(vec!["Original documentation".to_string()]),
                                priority: None,
                                external: Some("original::path::TestClass".to_string()),
                                is_boxed_object: false,
                                custom_impls: None,
                                clone: Some(true),
                                custom_destructor: None,
                                derive: Some(vec!["Debug".to_string()]),
                                serde: None,
                                const_value_type: None,
                                constants: None,
                                struct_fields: Some(vec![IndexMap::from([(
                                    "field1".to_string(),
                                    FieldData {
                                        r#type: "String".to_string(),
                                        doc: Some(vec!["Field documentation".to_string()]),
                                        ..Default::default()
                                    },
                                )])]),
                                enum_fields: None,
                                callback_typedef: None,
                                constructors: None,
                                functions: None,
                                use_patches: None,
                                repr: None,
                                generic_params: None,
                                type_alias: None,
                                vec_ref_element_type: None,
                                vec_ref_is_mut: false,
                                vec_element_type: None,
                            },
                        )]),
                    },
                )]),
            },
        )]));

        // Create a patch that only updates struct_fields, leaving doc and external unchanged
        let patch = ApiPatch {
            versions: BTreeMap::from([(
                "1.0.0".to_string(),
                VersionPatch {
                    modules: BTreeMap::from([(
                        "test_module".to_string(),
                        ModulePatch {
                            doc: None,
                            classes: BTreeMap::from([(
                                "TestClass".to_string(),
                                ClassPatch {
                                    // Only updating struct_fields, doc and external are None
                                    doc: None,
                                    external: None,
                                    struct_fields: Some(vec![IndexMap::from([
                                        (
                                            "field1".to_string(),
                                            FieldData {
                                                r#type: "UpdatedType".to_string(),
                                                doc: Some(vec!["Field documentation".to_string()]),
                                                ..Default::default()
                                            },
                                        ),
                                        (
                                            "field2".to_string(),
                                            FieldData {
                                                r#type: "NewField".to_string(),
                                                ..Default::default()
                                            },
                                        ),
                                    ])]),
                                    ..Default::default()
                                },
                            )]),
                        },
                    )]),
                },
            )]),
        };

        // Apply the patch
        let result = patch.apply(&mut api_data);
        assert!(result.is_ok(), "Patch application should succeed");

        // Verify that doc and external were preserved
        let class_data = &api_data.0["1.0.0"].api["test_module"].classes["TestClass"];

        assert_eq!(
            class_data.doc,
            Some(vec!["Original documentation".to_string()]),
            "Documentation should be preserved when not in patch"
        );

        assert_eq!(
            class_data.external,
            Some("original::path::TestClass".to_string()),
            "External path should be preserved when not in patch"
        );

        assert_eq!(
            class_data.clone,
            Some(true),
            "Clone flag should be preserved when not in patch"
        );

        assert_eq!(
            class_data.derive,
            Some(vec!["Debug".to_string()]),
            "Derive attributes should be preserved when not in patch"
        );

        // Verify that struct_fields were updated
        assert!(
            class_data.struct_fields.is_some(),
            "Struct fields should be present"
        );
        let fields = class_data.struct_fields.as_ref().unwrap().first().unwrap();

        assert_eq!(
            fields.get("field1").map(|f| f.r#type.as_str()),
            Some("UpdatedType"),
            "Existing field should be updated"
        );

        assert_eq!(
            fields.get("field2").map(|f| f.r#type.as_str()),
            Some("NewField"),
            "New field should be added"
        );
    }

    #[test]
    fn test_patch_can_update_fields() {
        // Create a test API with a class
        let mut api_data = ApiData(BTreeMap::from([(
            "1.0.0".to_string(),
            VersionData {
                apiversion: 1,
                git: "test".to_string(),
                date: "2025-01-01".to_string(),
                installation: Default::default(),
                package: None,
                examples: vec![],
                notes: vec![],
                apps: Default::default(),
                subsets: Default::default(),
                api: IndexMap::from([(
                    "test_module".to_string(),
                    ModuleData {
                        doc: Some(vec!["Test module".to_string()]),
                        priority: None,
                        classes: IndexMap::from([(
                            "TestClass".to_string(),
                            ClassData {
                                doc: Some(vec!["Original documentation".to_string()]),
                                external: Some("original::path::TestClass".to_string()),
                                ..Default::default()
                            },
                        )]),
                    },
                )]),
            },
        )]));

        // Create a patch that updates both doc and external
        let patch = ApiPatch {
            versions: BTreeMap::from([(
                "1.0.0".to_string(),
                VersionPatch {
                    modules: BTreeMap::from([(
                        "test_module".to_string(),
                        ModulePatch {
                            doc: None,
                            classes: BTreeMap::from([(
                                "TestClass".to_string(),
                                ClassPatch {
                                    doc: Some(vec!["Updated documentation".to_string()]),
                                    external: Some("new::path::TestClass".to_string()),
                                    ..Default::default()
                                },
                            )]),
                        },
                    )]),
                },
            )]),
        };

        // Apply the patch
        let result = patch.apply(&mut api_data);
        assert!(result.is_ok(), "Patch application should succeed");

        // Verify that doc and external were updated
        let class_data = &api_data.0["1.0.0"].api["test_module"].classes["TestClass"];

        assert_eq!(
            class_data.doc,
            Some(vec!["Updated documentation".to_string()]),
            "Documentation should be updated when in patch"
        );

        assert_eq!(
            class_data.external,
            Some("new::path::TestClass".to_string()),
            "External path should be updated when in patch"
        );
    }

    /// The patches of a folder apply in file-name order: the scan numbers its
    /// patches for that, and a pending `add_*` must go before a later
    /// `remove_*` of the same entry. `read_dir` order is the file system's.
    #[test]
    fn patches_in_a_folder_apply_in_file_name_order() {
        let dir = tempfile::tempdir().expect("temp dir");
        let names = [
            "remove_x_m.patch.json",
            "0002_modify_b.patch.json",
            "add_x_m.patch.json",
            "0001_add_a.patch.json",
            "0010_remove_c.patch.json",
        ];
        for name in names {
            fs::write(dir.path().join(name), r#"{"versions": {}}"#).expect("patch written");
        }
        let loaded: Vec<String> = ApiPatch::from_directory(dir.path())
            .expect("folder loads")
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert_eq!(
            loaded,
            vec![
                "0001_add_a.patch.json",
                "0002_modify_b.patch.json",
                "0010_remove_c.patch.json",
                "add_x_m.patch.json",
                "remove_x_m.patch.json",
            ]
        );
    }

    /// AUTOFIX6 "seen broken": `ClassPatch::is_empty` ignored the `remove_*`
    /// lists, so a move patch that also removes functions moved the class and
    /// dropped the removals (the moved class is patched only when the patch
    /// is not empty). A removal-only patch is not empty - and still never
    /// creates a class it names but the module does not have.
    #[test]
    fn a_patch_that_only_removes_is_not_empty_and_creates_no_class() {
        let removes = ClassPatch {
            remove_functions: Some(vec!["a".to_string()]),
            ..Default::default()
        };
        assert!(!removes.is_empty());
        assert!(!ClassPatch { remove_constructors: Some(vec!["c".to_string()]), ..Default::default() }.is_empty());
        assert!(!ClassPatch { remove_derive: Some(vec!["Hash".to_string()]), ..Default::default() }.is_empty());
        assert!(!ClassPatch { remove_custom_impls: Some(vec!["Drop".to_string()]), ..Default::default() }.is_empty());
        assert!(ClassPatch::default().is_empty());

        let body = |name: &str| serde_json::json!({"fn_args": [{"self": "ref"}], "fn_body": format!("object.{name}()")});
        let mut api: ApiData = serde_json::from_value(serde_json::json!({
            "1.0.0": {"apiversion": 1, "git": "", "date": "", "api": {"widgets": {"classes": {
                "T": {"external": "azul_layout::widgets::t::T", "functions": {"a": body("a"), "b": body("b")}}
            }}}}
        }))
        .expect("test api parses");
        let patch: ApiPatch = serde_json::from_value(serde_json::json!({"versions": {"1.0.0": {"modules": {
            "widgets": {"classes": {
                "T": {"move_to_module": "shells", "remove_functions": ["a"]},
                "Missing": {"remove_functions": ["x"]}
            }}
        }}}}))
        .expect("test patch parses");
        patch.apply(&mut api).expect("applies");
        let v = api.get_version("1.0.0").expect("version");
        let functions: Vec<&String> = v.api["shells"].classes["T"].functions.iter().flat_map(|f| f.keys()).collect();
        assert_eq!(functions, vec!["b"], "moved AND the removal applied");
        assert!(!v.api["widgets"].classes.contains_key("Missing"), "no class from a removal");
        assert!(!v.api["widgets"].classes.contains_key("T"));
    }

    /// Every patch of the wave-6 round said "Successfully applied", and one
    /// method per new type was in api.json afterwards. A function a patch
    /// writes and a later patch of the round drops (a replace-mode map) is
    /// reported; one a later patch removes on purpose is not.
    #[test]
    fn the_apply_reports_a_function_a_later_patch_dropped() {
        let dir = tempfile::tempdir().expect("temp dir");
        let write = |name: &str, json: serde_json::Value| {
            fs::write(dir.path().join(name), json.to_string()).expect("patch written");
        };
        let class_patch = |cp: serde_json::Value| {
            serde_json::json!({"versions": {"1.0.0": {"modules": {"widgets": {"classes": {"T": cp}}}}}})
        };
        let body = |name: &str| serde_json::json!({"fn_args": [{"self": "ref"}], "fn_body": format!("object.{name}()")});
        write(
            "add_t_a.patch.json",
            class_patch(serde_json::json!({"functions": {"a": body("a"), "gone_later": body("gone_later")}, "add_functions": true})),
        );
        // replace mode: drops `a`
        write("add_t_b.patch.json", class_patch(serde_json::json!({"functions": {"b": body("b")}})));
        write(
            "remove_t_gone_later.patch.json",
            class_patch(serde_json::json!({"remove_functions": ["gone_later"]})),
        );

        let mut api: ApiData = serde_json::from_value(serde_json::json!({
            "1.0.0": {"apiversion": 1, "git": "", "date": "", "api": {"widgets": {"classes": {
                "T": {"external": "azul_layout::widgets::t::T"}
            }}}}
        }))
        .expect("test api parses");
        let stats = apply_patches_from_directory(&mut api, dir.path()).expect("applies");
        let dropped: Vec<&(String, String)> = stats
            .patch_errors
            .iter()
            .filter(|(_, e)| e.contains("not in api.json after the round"))
            .collect();
        assert_eq!(dropped.len(), 1, "{:?}", stats.patch_errors);
        assert_eq!(dropped[0].0, "add_t_a.patch.json");
        assert!(dropped[0].1.starts_with("T.a "), "{:?}", dropped[0]);
        assert!(stats.has_errors());
    }
}

/// Rename classes where the external path's last segment differs from the API name
/// This updates all references throughout the API
pub fn normalize_class_names(api_data: &mut ApiData) -> Result<usize> {
    let mut renames = Vec::new();

    // The prefix used in generated code
    const PREFIX: &str = "Az";

    // First pass: collect all renames needed
    for (version_name, version_data) in &api_data.0 {
        for (module_name, module_data) in &version_data.api {
            for (class_name, class_data) in &module_data.classes {
                if let Some(ref external) = class_data.external {
                    // Extract last segment from external path
                    let external_name = external.rsplit("::").next().unwrap_or(external.as_str());

                    // If names don't match, schedule rename
                    if external_name != class_name {
                        // IMPORTANT: Don't rename if external_name starts with PREFIX
                        // because that would cause double-prefixing (AzAzString)
                        // The api.json should use the UNPREFIXED name (String, not AzString)
                        if external_name.starts_with(PREFIX) {
                            // Skip - the external path has prefix, api.json name should be without
                            // prefix
                            continue;
                        }

                        renames.push((
                            version_name.clone(),
                            module_name.clone(),
                            class_name.clone(),
                            external_name.to_string(),
                        ));
                    }
                }
            }
        }
    }

    let rename_count = renames.len();

    if rename_count == 0 {
        return Ok(0);
    }

    println!("\n[refresh] Normalizing {} class names...", rename_count);

    // Second pass: apply renames
    for (version_name, module_name, old_name, new_name) in renames {
        println!(
            "  {} → {} (in {}.{})",
            old_name, new_name, module_name, version_name
        );

        // Get mutable reference to the version
        if let Some(version_data) = api_data.0.get_mut(&version_name) {
            // Rename in the class map
            if let Some(module_data) = version_data.api.get_mut(&module_name) {
                if let Some(class_data) = module_data.classes.shift_remove(&old_name) {
                    module_data.classes.insert(new_name.clone(), class_data);
                }
            }

            // Update all type references throughout the API
            update_type_references(&mut version_data.api, &old_name, &new_name);
        }
    }

    Ok(rename_count)
}

/// Update all type references in the API from old_name to new_name
fn update_type_references(api: &mut IndexMap<String, ModuleData>, old_name: &str, new_name: &str) {
    for module_data in api.values_mut() {
        for class_data in module_data.classes.values_mut() {
            // Update struct fields
            if let Some(ref mut struct_fields) = class_data.struct_fields {
                for field_map in struct_fields.iter_mut() {
                    for field_data in field_map.values_mut() {
                        if field_data.r#type == old_name {
                            field_data.r#type = new_name.to_string();
                        }
                    }
                }
            }

            // Update enum variants
            if let Some(ref mut enum_fields) = class_data.enum_fields {
                for variant_map in enum_fields.iter_mut() {
                    for variant_data in variant_map.values_mut() {
                        if let Some(ref mut variant_type) = variant_data.r#type {
                            if variant_type == old_name {
                                *variant_type = new_name.to_string();
                            }
                        }
                    }
                }
            }

            // Update callback typedef
            if let Some(ref mut callback_typedef) = class_data.callback_typedef {
                // Update fn_args
                for arg in &mut callback_typedef.fn_args {
                    if arg.r#type == old_name {
                        arg.r#type = new_name.to_string();
                    }
                }

                // Update return type
                if let Some(ref mut ret) = callback_typedef.returns {
                    if ret.r#type == old_name {
                        ret.r#type = new_name.to_string();
                    }
                }
            }

            // Update constructors
            if let Some(ref mut constructors) = class_data.constructors {
                for constructor in constructors.values_mut() {
                    // Update fn_args (Vec<IndexMap<String, String>>)
                    for arg_map in &mut constructor.fn_args {
                        // Each arg_map is {"arg_name": "type"}
                        for (_, arg_type) in arg_map.iter_mut() {
                            if arg_type == old_name {
                                *arg_type = new_name.to_string();
                            }
                        }
                    }

                    // Update return type
                    if let Some(ref mut ret) = constructor.returns {
                        if ret.r#type == old_name {
                            ret.r#type = new_name.to_string();
                        }
                    }
                }
            }

            // Update functions
            if let Some(ref mut functions) = class_data.functions {
                for function in functions.values_mut() {
                    // Update fn_args (Vec<IndexMap<String, String>>)
                    for arg_map in &mut function.fn_args {
                        // Each arg_map is {"arg_name": "type"}
                        for (_, arg_type) in arg_map.iter_mut() {
                            if arg_type == old_name {
                                *arg_type = new_name.to_string();
                            }
                        }
                    }

                    // Update return type
                    if let Some(ref mut ret) = function.returns {
                        if ret.r#type == old_name {
                            ret.r#type = new_name.to_string();
                        }
                    }
                }
            }
        }
    }
}
