//! Where a type of the API was found, the look for a type in the workspace, and the functions that every `Vec` type of the API has.

use std::fmt;

use crate::{
    autofix::{message::AutofixMessages, unified_index::TypeLookup},
    patch::index::ParsedTypeInfo,
};

/// Tracks where a type was discovered from
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TypeOrigin {
    /// Type was directly referenced in the API
    ApiReference,
    /// Type was found in a struct field
    StructField {
        parent_type: String,
        field_name: String,
    },
    /// Type was found in an enum variant
    EnumVariant {
        parent_type: String,
        variant_name: String,
    },
    /// Type was found in a type alias
    TypeAlias { parent_type: String },
    /// Type was found as a generic argument (e.g., T in CssPropertyValue<T>)
    GenericArgument { parent_type: String },
    /// Type was found in a callback typedef parameter
    CallbackParameter { parent_type: String },
    /// Type was found as a callback argument
    CallbackArg { parent_type: String },
    /// Type was found as a callback return type
    CallbackReturn { parent_type: String },
}

impl fmt::Display for TypeOrigin {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::ApiReference => write!(f, "Referenced in API"),
            Self::StructField {
                parent_type,
                field_name,
            } => {
                write!(f, "Field '{}' in struct '{}'", field_name, parent_type)
            }
            Self::EnumVariant {
                parent_type,
                variant_name,
            } => {
                write!(f, "Variant '{}' in enum '{}'", variant_name, parent_type)
            }
            Self::TypeAlias { parent_type } => {
                write!(f, "Type alias in '{}'", parent_type)
            }
            Self::GenericArgument { parent_type } => {
                write!(f, "Generic argument in type '{}'", parent_type)
            }
            Self::CallbackParameter { parent_type } => {
                write!(f, "Callback parameter in '{}'", parent_type)
            }
            Self::CallbackArg { parent_type } => {
                write!(f, "Callback argument in '{}'", parent_type)
            }
            Self::CallbackReturn { parent_type } => {
                write!(f, "Callback return type in '{}'", parent_type)
            }
        }
    }
}

/// Find a type in workspace and verify it matches the expected path
pub fn find_type_in_workspace<T: TypeLookup>(
    workspace_index: &T,
    class_name: &str,
    expected_path: &str,
    messages: &mut AutofixMessages,
) -> Option<ParsedTypeInfo> {
    // Extract simple name from path
    let simple_name = expected_path.split("::").last().unwrap_or(class_name);

    // Try to find by full path first
    if let Some(type_info) = workspace_index.find_type_by_path(expected_path) {
        return Some(type_info);
    }

    // Try to find by simple name
    if let Some(candidates) = workspace_index.find_type(simple_name) {
        if candidates.len() == 1 {
            return Some(candidates[0].clone());
        }

        // Multiple matches, try to find the one matching the expected path
        for candidate in &candidates {
            if candidate.full_path == expected_path {
                return Some(candidate.clone());
            }
        }

        // No exact match, use first one
        // (no warning needed - this is expected behavior)
        return Some(candidates[0].clone());
    }

    // Try string search as fallback
    workspace_index.find_type_by_string_search(simple_name)
}

/// Check if a type name represents a Vec type
fn is_vec_type(type_name: &str) -> bool {
    type_name.ends_with("Vec")
        && !type_name.ends_with("VecDestructor")
        && !type_name.ends_with("VecDestructorType")
        && !type_name.starts_with("Option") // Option*Vec are Option types, not Vec types
}

/// Check if a type name represents an Option type
fn is_option_type(type_name: &str) -> bool {
    type_name.starts_with("Option")
}

/// Check if a type name represents a Result type
fn is_result_type(type_name: &str) -> bool {
    type_name.ends_with("Result")
}

/// Generate standard Vec functions: create(), len(), capacity(), is_empty(), get(), as_slice()
/// If `known_types` is provided, only generates c_get/as_c_slice/as_c_slice_range
/// when the required Option/Slice types exist.
pub fn generate_vec_functions(
    type_name: &str,
    element_type: &str,
    lowercase_type_name: &str,
    known_types: Option<&std::collections::HashSet<String>>,
) -> indexmap::IndexMap<String, crate::api::FunctionData> {
    use indexmap::IndexMap;

    use crate::api::{FunctionData, ReturnTypeData};

    let mut functions = IndexMap::new();

    // create() - creates an empty Vec
    let create_args = Vec::new();
    functions.insert(
        "create".to_string(),
        FunctionData {
            doc: Some(vec![format!("Creates an empty `{}`", type_name)]),
            fn_args: create_args,
            returns: Some(ReturnTypeData {
                r#type: type_name.to_string(),
                doc: None,
            }),
            fn_body: Some("Self::new()".to_string()),
            ..Default::default()
        },
    );

    // with_capacity(cap: usize) - creates a Vec with given capacity
    let mut with_cap_args = Vec::new();
    let mut cap_arg = IndexMap::new();
    cap_arg.insert("cap".to_string(), "usize".to_string());
    with_cap_args.push(cap_arg);
    functions.insert(
        "with_capacity".to_string(),
        FunctionData {
            doc: Some(vec![format!(
                "Creates a `{}` with a given capacity",
                type_name
            )]),
            fn_args: with_cap_args,
            returns: Some(ReturnTypeData {
                r#type: type_name.to_string(),
                doc: None,
            }),
            fn_body: Some("Self::with_capacity(cap)".to_string()),
            ..Default::default()
        },
    );

    // len(&self) -> usize
    let mut len_args = Vec::new();
    let mut self_arg = IndexMap::new();
    self_arg.insert("self".to_string(), "ref".to_string());
    len_args.push(self_arg);
    functions.insert(
        "len".to_string(),
        FunctionData {
            doc: Some(vec!["Returns the number of elements in the Vec".to_string()]),
            fn_args: len_args,
            returns: Some(ReturnTypeData {
                r#type: "usize".to_string(),
                doc: None,
            }),
            fn_body: Some(format!("{}.len()", lowercase_type_name)),
            ..Default::default()
        },
    );

    // capacity(&self) -> usize
    let mut cap_args = Vec::new();
    let mut self_arg = IndexMap::new();
    self_arg.insert("self".to_string(), "ref".to_string());
    cap_args.push(self_arg);
    functions.insert(
        "capacity".to_string(),
        FunctionData {
            doc: Some(vec!["Returns the capacity of the Vec".to_string()]),
            fn_args: cap_args,
            returns: Some(ReturnTypeData {
                r#type: "usize".to_string(),
                doc: None,
            }),
            fn_body: Some(format!("{}.capacity()", lowercase_type_name)),
            ..Default::default()
        },
    );

    // is_empty(&self) -> bool
    let mut is_empty_args = Vec::new();
    let mut self_arg = IndexMap::new();
    self_arg.insert("self".to_string(), "ref".to_string());
    is_empty_args.push(self_arg);
    functions.insert(
        "is_empty".to_string(),
        FunctionData {
            doc: Some(vec!["Returns whether the Vec is empty".to_string()]),
            fn_args: is_empty_args,
            returns: Some(ReturnTypeData {
                r#type: "bool".to_string(),
                doc: None,
            }),
            fn_body: Some(format!("{}.is_empty()", lowercase_type_name)),
            ..Default::default()
        },
    );

    // c_get(&self, index: usize) -> OptionElement
    // C-API compatible get function that returns a copy wrapped in OptionElement
    // NOTE: Returns OptionElement for FFI safety (wrapped in Option type)
    // Only generate if Option type exists (when known_types is provided)
    // Use canonicalize_option_type_name to get correct casing (OptionU8, not Optionu8)
    let option_element_type = super::utils::canonicalize_option_type_name(element_type);
    let slice_type = format!("{}Slice", type_name);

    let option_type_exists = known_types
        .map(|kt| kt.contains(&option_element_type))
        .unwrap_or(true); // If no known_types provided, assume type exists

    let slice_type_exists = known_types
        .map(|kt| kt.contains(&slice_type))
        .unwrap_or(true); // If no known_types provided, assume type exists

    if option_type_exists {
        let mut get_args = Vec::new();
        let mut self_arg = IndexMap::new();
        self_arg.insert("self".to_string(), "ref".to_string());
        get_args.push(self_arg);
        let mut index_arg = IndexMap::new();
        index_arg.insert("index".to_string(), "usize".to_string());
        get_args.push(index_arg);
        functions.insert(
            "c_get".to_string(),
            FunctionData {
                doc: Some(vec![format!(
                    "Returns a copy of the element at the given index, or None if out of bounds. \
                     C-API compatible."
                )]),
                fn_args: get_args,
                returns: Some(ReturnTypeData {
                    r#type: option_element_type,
                    doc: None,
                }),
                fn_body: Some(format!("{}.c_get(index).into()", lowercase_type_name)),
                ..Default::default()
            },
        );
    }

    // as_c_slice(&self) -> FooVecSlice
    // Returns a C-compatible slice struct with ptr and len
    // Only generate if Slice type exists (when known_types is provided)
    if slice_type_exists {
        let mut as_c_slice_args = Vec::new();
        let mut self_arg = IndexMap::new();
        self_arg.insert("self".to_string(), "ref".to_string());
        as_c_slice_args.push(self_arg);
        functions.insert(
            "as_c_slice".to_string(),
            FunctionData {
                doc: Some(vec![format!(
                    "Returns a C-compatible slice of the entire Vec as a `{}`.",
                    slice_type
                )]),
                fn_args: as_c_slice_args,
                returns: Some(ReturnTypeData {
                    r#type: slice_type.clone(),
                    doc: None,
                }),
                fn_body: Some(format!("{}.as_c_slice()", lowercase_type_name)),
                ..Default::default()
            },
        );

        // as_c_slice_range(&self, start: usize, end: usize) -> FooVecSlice
        // Returns a C-compatible slice of a range within the Vec
        let mut as_c_slice_range_args = Vec::new();
        let mut self_arg = IndexMap::new();
        self_arg.insert("self".to_string(), "ref".to_string());
        as_c_slice_range_args.push(self_arg);
        let mut start_arg = IndexMap::new();
        start_arg.insert("start".to_string(), "usize".to_string());
        as_c_slice_range_args.push(start_arg);
        let mut end_arg = IndexMap::new();
        end_arg.insert("end".to_string(), "usize".to_string());
        as_c_slice_range_args.push(end_arg);
        functions.insert(
            "as_c_slice_range".to_string(),
            FunctionData {
                doc: Some(vec![format!(
                    "Returns a C-compatible slice of a range within the Vec. Range is clamped to \
                     valid bounds."
                )]),
                fn_args: as_c_slice_range_args,
                returns: Some(ReturnTypeData {
                    r#type: slice_type,
                    doc: None,
                }),
                fn_body: Some(format!(
                    "{}.as_c_slice_range(start, end)",
                    lowercase_type_name
                )),
                ..Default::default()
            },
        );
    }

    // from_item(item: Element) -> Self
    // Creates a Vec containing a single element
    let mut from_item_args = Vec::new();
    let mut item_arg = IndexMap::new();
    item_arg.insert("item".to_string(), element_type.to_string());
    from_item_args.push(item_arg);
    functions.insert(
        "from_item".to_string(),
        FunctionData {
            doc: Some(vec![format!(
                "Creates a `{}` containing a single element",
                type_name
            )]),
            fn_args: from_item_args,
            returns: Some(ReturnTypeData {
                r#type: type_name.to_string(),
                doc: None,
            }),
            fn_body: Some("Self::from_item(item)".to_string()),
            ..Default::default()
        },
    );

    // copy_from_ptr(ptr: *const Element, len: usize) -> Self
    // Copies elements from a C array into a Vec
    let mut copy_from_ptr_args = Vec::new();
    let mut ptr_arg = IndexMap::new();
    ptr_arg.insert("ptr".to_string(), format!("*const {}", element_type));
    copy_from_ptr_args.push(ptr_arg);
    let mut len_arg = IndexMap::new();
    len_arg.insert("len".to_string(), "usize".to_string());
    copy_from_ptr_args.push(len_arg);
    functions.insert(
        "copy_from_ptr".to_string(),
        FunctionData {
            doc: Some(vec![format!(
                "Copies elements from a C array into a `{}`. The array must be valid for `len` \
                 elements.",
                type_name
            )]),
            fn_args: copy_from_ptr_args,
            returns: Some(ReturnTypeData {
                r#type: type_name.to_string(),
                doc: None,
            }),
            fn_body: Some("unsafe { Self::copy_from_ptr(ptr, len) }".to_string()),
            ..Default::default()
        },
    );

    functions
}

/// Convert CamelCase to snake_case
///
/// Examples:
/// - "DomVec" -> "dom_vec"
/// - "AccessibilityActionVec" -> "accessibility_action_vec"
fn to_snake_case(s: &str) -> String {
    let mut result = String::new();
    for (i, c) in s.chars().enumerate() {
        if c.is_uppercase() {
            if i > 0 {
                result.push('_');
            }
            result.push(c.to_ascii_lowercase());
        } else {
            result.push(c);
        }
    }
    result
}
