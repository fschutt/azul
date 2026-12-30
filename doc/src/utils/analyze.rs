use std::collections::HashSet;

use crate::api::{ClassData, VersionData};

// Basic Rust types that are treated as primitives
const BASIC_TYPES: [&str; 19] = [
    "bool", "f32", "f64", "fn", "i128", "i16", "i32", "i64", "i8", "isize", "slice", "u128", "u16",
    "u32", "u64", "u8", "()", "usize", "c_void",
];

/// Check if an argument type is a primitive type
pub fn is_primitive_arg(arg: &str) -> bool {
    BASIC_TYPES.contains(&get_stripped_arg(arg))
}

/// Strip reference/pointer specifiers from a type
pub fn get_stripped_arg(arg: &str) -> &str {
    let arg = arg.trim();
    let arg = arg.strip_prefix("&").unwrap_or(arg);
    let arg = arg.strip_prefix("&mut").unwrap_or(arg);
    let arg = arg.strip_prefix("*const").unwrap_or(arg);
    let arg = arg.strip_prefix("*mut").unwrap_or(arg);
    arg.trim()
}

/// Analyze a type string and return its components
///
/// Returns (prefix, base_type, suffix)
/// Example: "&mut Vec<T>" returns ("&mut ", "Vec", "<T>")
pub fn analyze_type(arg_type: &str) -> (String, String, String) {
    // Determine the prefix (reference/pointer type)
    let mut starts = String::new();
    let mut arg_type_clean = arg_type.to_string();

    if arg_type.starts_with("&mut") {
        starts = "&mut ".to_string();
        arg_type_clean = arg_type.replace("&mut", "");
    } else if arg_type.starts_with('&') {
        starts = "&".to_string();
        arg_type_clean = arg_type.replace('&', "");
    } else if arg_type.starts_with("* const") {
        // Handle "* const" with space (from syn/api.json)
        starts = "* const ".to_string();
        arg_type_clean = arg_type.replace("* const", "");
    } else if arg_type.starts_with("*const") {
        starts = "*const ".to_string();
        arg_type_clean = arg_type.replace("*const", "");
    } else if arg_type.starts_with("* mut") {
        // Handle "* mut" with space (from syn/api.json)
        starts = "* mut ".to_string();
        arg_type_clean = arg_type.replace("* mut", "");
    } else if arg_type.starts_with("*mut") {
        starts = "*mut ".to_string();
        arg_type_clean = arg_type.replace("*mut", "");
    }

    arg_type_clean = arg_type_clean.trim().to_string();

    // Handle array types: [T; N]
    let mut ends = String::new();
    if arg_type_clean.starts_with('[') && arg_type_clean.ends_with(']') {
        let arg_type_parts: Vec<String> = arg_type_clean[1..arg_type_clean.len() - 1]
            .split(';')
            .map(|s| s.to_string())
            .collect();
        if arg_type_parts.len() > 1 {
            arg_type_clean = arg_type_parts[0].trim().to_string();
            starts.push('['); // Add opening bracket to prefix
            ends = format!("; {}]", arg_type_parts[1].trim());
        }
    }

    (starts, arg_type_clean, ends)
}

/// Search for a class by name in all modules
pub fn search_for_class_by_class_name<'a>(
    version_data: &'a VersionData,
    searched_class_name: &str,
) -> Option<(&'a str, &'a str)> {
    // Get the latest version
    for (module_name, module) in &version_data.api {
        for (class_name, _) in &module.classes {
            if class_name == searched_class_name {
                return Some((module_name, class_name));
            }
        }
    }

    None
}

/// Get a class by module name and class name
pub fn get_class<'a>(
    version_data: &'a VersionData,
    module_name: &str,
    class_name: &str,
) -> Option<&'a ClassData> {
    version_data.api.get(module_name)?.classes.get(class_name)
}

/// Check if a class is a typedef
pub fn class_is_typedef(class: &ClassData) -> bool {
    class.callback_typedef.is_some()
}

/// Check if a class has a recursive destructor
pub fn has_recursive_destructor(version_data: &VersionData, class: &ClassData) -> bool {
    let mut visited = HashSet::new();
    has_recursive_destructor_inner(version_data, class, &mut visited)
}

/// Inner function with cycle detection
fn has_recursive_destructor_inner(
    version_data: &VersionData,
    class: &ClassData,
    visited: &mut HashSet<String>,
) -> bool {
    // Simple typedef has no destructor
    if class_is_typedef(class) {
        return false;
    }

    // Explicit custom destructor or external boxed object
    let has_custom_destructor = class.custom_destructor.unwrap_or(false);
    let is_boxed_object = class.is_boxed_object;
    let treat_external_as_ptr = class.external.is_some() && is_boxed_object;

    if has_custom_destructor || treat_external_as_ptr {
        return true;
    }

    // Check struct fields for types with destructors
    if let Some(struct_fields) = &class.struct_fields {
        for field_map in struct_fields {
            for (_field_name, field_data) in field_map {
                let field_type = &field_data.r#type;
                let (_, field_type_base, _) = analyze_type(field_type);

                if !is_primitive_arg(&field_type_base) {
                    // Skip if already visited (cycle detection)
                    if visited.contains(&field_type_base) {
                        continue;
                    }

                    if let Some((module_name, class_name)) =
                        search_for_class_by_class_name(version_data, &field_type_base)
                    {
                        if let Some(field_class) = get_class(version_data, module_name, class_name)
                        {
                            visited.insert(field_type_base.clone());
                            if has_recursive_destructor_inner(version_data, field_class, visited) {
                                return true;
                            }
                        }
                    }
                }
            }
        }
    }

    // Check enum variants for types with destructors
    if let Some(enum_fields) = &class.enum_fields {
        for variant_map in enum_fields {
            for (_, variant_data) in variant_map {
                if let Some(variant_type) = &variant_data.r#type {
                    let (_, variant_type_base, _) = analyze_type(variant_type);

                    if !is_primitive_arg(&variant_type_base) {
                        // Skip if already visited (cycle detection)
                        if visited.contains(&variant_type_base) {
                            continue;
                        }

                        if let Some((module_name, class_name)) =
                            search_for_class_by_class_name(version_data, &variant_type_base)
                        {
                            if let Some(variant_class) =
                                get_class(version_data, module_name, class_name)
                            {
                                visited.insert(variant_type_base.clone());
                                if has_recursive_destructor_inner(
                                    version_data,
                                    variant_class,
                                    visited,
                                ) {
                                    return true;
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    false
}

/// Check if an enum type is a tagged union
pub fn enum_is_union(
    enum_fields: &Vec<indexmap::IndexMap<String, crate::api::EnumVariantData>>,
) -> bool {
    for variant in enum_fields {
        for (_, variant_data) in variant {
            if variant_data.r#type.is_some() {
                return true;
            }
        }
    }
    false
}
