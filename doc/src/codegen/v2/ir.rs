//! Intermediate Representation (IR) for code generation
//!
//! This module defines the data structures that represent the complete
//! API surface in a language-agnostic way. The IR is built from api.json
//! and then consumed by language-specific generators.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use indexmap::IndexMap;

// ============================================================================
// Top-level IR
// ============================================================================

/// Complete IR built from api.json
///
/// This is the "source of truth" for all code generation.
/// Language-specific generators consume this IR with different configurations.
#[derive(Debug, Clone)]
pub struct CodegenIR {
    /// All struct definitions
    pub structs: Vec<StructDef>,

    /// All enum definitions
    pub enums: Vec<EnumDef>,

    /// All functions (including trait functions like _deepCopy, _delete)
    pub functions: Vec<FunctionDef>,

    /// Type aliases
    pub type_aliases: Vec<TypeAliasDef>,

    /// Constants
    pub constants: Vec<ConstantDef>,

    /// Callback typedefs (function pointer types)
    pub callback_typedefs: Vec<CallbackTypedefDef>,

    /// Lookup table: type name → module name
    pub type_to_module: BTreeMap<String, String>,

    /// Lookup table: type name → external path (e.g., "azul_core::dom::Dom")
    pub type_to_external: BTreeMap<String, String>,

    /// Module-level documentation from api.json (module name → first doc line)
    pub module_docs: BTreeMap<String, String>,

    /// The api.json version these definitions came from (e.g. "0.2.0").
    /// Version-bearing emitters (rockspec/gemspec/package.json/cabal/asd/
    /// Perl $VERSION/…) MUST use this instead of hardcoding a release number.
    pub api_version: String,

    /// Name lookups over the lists above, made by [`CodegenIR::index_names`] when the IR is
    /// complete. A lookup uses it while the lists have the lengths they had then and the entry
    /// it names still has that name, and scans the list otherwise, so a test that adds a
    /// struct to the IR after the index was made still finds it.
    pub index: Option<Arc<IrIndex>>,
}

/// Name lookups over a [`CodegenIR`]: the position of the first definition of each name.
#[derive(Debug, Clone, Default)]
pub struct IrIndex {
    /// The lengths of structs, enums, type_aliases, functions and callback_typedefs when the index was made.
    lengths: [usize; 5],
    structs: HashMap<String, usize>,
    enums: HashMap<String, usize>,
    type_aliases: HashMap<String, usize>,
    functions_by_c_name: HashMap<String, usize>,
    /// The places in `functions` of the functions of each class, in the order of the list.
    functions_by_class: HashMap<String, Vec<usize>>,
    callback_typedefs: HashSet<String>,
}

impl IrIndex {
    fn lengths_of(ir: &CodegenIR) -> [usize; 5] {
        [ir.structs.len(), ir.enums.len(), ir.type_aliases.len(), ir.functions.len(), ir.callback_typedefs.len()]
    }

    fn build(ir: &CodegenIR) -> Self {
        fn first_positions<'a>(names: impl Iterator<Item = &'a str>) -> HashMap<String, usize> {
            let mut positions = HashMap::new();
            for (position, name) in names.enumerate() {
                positions.entry(name.to_string()).or_insert(position);
            }
            positions
        }
        let mut functions_by_class: HashMap<String, Vec<usize>> = HashMap::new();
        for (position, f) in ir.functions.iter().enumerate() {
            functions_by_class.entry(f.class_name.clone()).or_default().push(position);
        }
        Self {
            lengths: Self::lengths_of(ir),
            structs: first_positions(ir.structs.iter().map(|s| s.name.as_str())),
            enums: first_positions(ir.enums.iter().map(|e| e.name.as_str())),
            type_aliases: first_positions(ir.type_aliases.iter().map(|t| t.name.as_str())),
            functions_by_c_name: first_positions(ir.functions.iter().map(|f| f.c_name.as_str())),
            functions_by_class,
            callback_typedefs: ir.callback_typedefs.iter().map(|c| c.name.clone()).collect(),
        }
    }
}

/// The functions of one class, as [`CodegenIR::functions_for_class`] gives them.
pub enum ClassFunctions<'a> {
    /// Through the index of the IR: only the functions of the class are visited.
    Indexed { functions: &'a [FunctionDef], positions: std::slice::Iter<'a, usize> },
    /// Through a scan of the list, for an IR whose lists changed after the index was made.
    Scan { functions: std::slice::Iter<'a, FunctionDef>, class_name: String },
}

impl<'a> Iterator for ClassFunctions<'a> {
    type Item = &'a FunctionDef;

    fn next(&mut self) -> Option<&'a FunctionDef> {
        match self {
            Self::Indexed { functions, positions } => positions.next().map(|&position| &functions[position]),
            Self::Scan { functions, class_name } => functions.find(|f| f.class_name == *class_name),
        }
    }
}

impl CodegenIR {
    /// Create an empty IR
    pub fn new() -> Self {
        Self {
            structs: Vec::new(),
            enums: Vec::new(),
            functions: Vec::new(),
            type_aliases: Vec::new(),
            constants: Vec::new(),
            callback_typedefs: Vec::new(),
            type_to_module: BTreeMap::new(),
            type_to_external: BTreeMap::new(),
            module_docs: BTreeMap::new(),
            api_version: String::new(),
            index: None,
        }
    }

    /// Makes the name lookups of [`Self::find_struct`], [`Self::find_enum`], [`Self::find_type_alias`],
    /// [`Self::find_function`], [`Self::functions_for_class`], [`Self::variant_constructor`] and
    /// [`Self::is_value_aggregate`]: a hash lookup in place of a scan of the list. Call it when the lists are
    /// complete; a list that changes after it is scanned again by the lookups.
    pub fn index_names(&mut self) {
        self.index = Some(Arc::new(IrIndex::build(self)));
    }

    /// The index while it describes the lists as they are now.
    fn fresh_index(&self) -> Option<&IrIndex> {
        self.index.as_deref().filter(|ix| ix.lengths == IrIndex::lengths_of(self))
    }

    /// Get all types (structs + enums) in definition order
    pub fn all_types(&self) -> impl Iterator<Item = TypeDef<'_>> {
        let structs = self.structs.iter().map(TypeDef::Struct);
        let enums = self.enums.iter().map(TypeDef::Enum);
        structs.chain(enums)
    }

    /// Find a struct by name
    pub fn find_struct(&self, name: &str) -> Option<&StructDef> {
        if let Some(position) = self.fresh_index().and_then(|ix| ix.structs.get(name)) {
            if let Some(found) = self.structs.get(*position).filter(|s| s.name == name) {
                return Some(found);
            }
        } else if self.fresh_index().is_some() {
            return None;
        }
        self.structs.iter().find(|s| s.name == name)
    }

    /// The constructor of variant `variant` of enum `enum_name`
    /// (`AzTabIndex_overrideInParent`), generated or declared by api.json.
    pub fn variant_constructor(&self, enum_name: &str, variant: &str) -> Option<&FunctionDef> {
        let c_name = format!(
            "Az{}_{}",
            enum_name,
            super::ir_builder::variant_constructor_method_name(variant)
        );
        if let Some(position) = self.fresh_index().and_then(|ix| ix.functions_by_c_name.get(&c_name)) {
            if let Some(found) = self.functions.get(*position).filter(|f| f.c_name == c_name) {
                return Some(found);
            }
        } else if self.fresh_index().is_some() {
            return None;
        }
        self.functions.iter().find(|f| f.c_name == c_name)
    }

    /// The first function whose C name is `c_name` (`AzTabIndex_overrideInParent`).
    pub fn find_function(&self, c_name: &str) -> Option<&FunctionDef> {
        if let Some(position) = self.fresh_index().and_then(|ix| ix.functions_by_c_name.get(c_name)) {
            if let Some(found) = self.functions.get(*position).filter(|f| f.c_name == c_name) {
                return Some(found);
            }
        } else if self.fresh_index().is_some() {
            return None;
        }
        self.functions.iter().find(|f| f.c_name == c_name)
    }

    /// Whether a function has the C name `c_name`.
    pub fn has_function(&self, c_name: &str) -> bool {
        self.find_function(c_name).is_some()
    }

    /// The functions of the class `class_name` (the type the function belongs to, unprefixed), in the order of
    /// [`Self::functions`]. The result borrows the IR only, not the name.
    pub fn functions_for_class<'a>(&'a self, class_name: &str) -> ClassFunctions<'a> {
        match self.fresh_index() {
            Some(ix) => {
                let positions = ix.functions_by_class.get(class_name).map_or(&[][..], Vec::as_slice);
                ClassFunctions::Indexed { functions: &self.functions, positions: positions.iter() }
            }
            None => ClassFunctions::Scan { functions: self.functions.iter(), class_name: class_name.to_string() },
        }
    }

    /// Find an enum by name
    pub fn find_enum(&self, name: &str) -> Option<&EnumDef> {
        if let Some(position) = self.fresh_index().and_then(|ix| ix.enums.get(name)) {
            if let Some(found) = self.enums.get(*position).filter(|e| e.name == name) {
                return Some(found);
            }
        } else if self.fresh_index().is_some() {
            return None;
        }
        self.enums.iter().find(|e| e.name == name)
    }

    /// The `T` of an Option mirror (`None` + `Some(T)`), found by shape. Every
    /// binding maps these to its own optional (`Maybe`, `T?`, `Optional`), in
    /// both directions.
    pub fn option_payload(&self, name: &str) -> Option<&str> {
        let e = self.find_enum(name)?;
        if !e.generic_params.is_empty() || !e.variants.iter().any(|v| v.name == "None") {
            return None;
        }
        match &e.variants.iter().find(|v| v.name == "Some")?.kind {
            EnumVariantKind::Tuple(types) if types.len() == 1 => Some(types[0].0.as_str()),
            _ => None,
        }
    }

    /// The `(ok, err)` payloads of a Result mirror (`Ok` + `Err` and nothing
    /// else), found by shape; a unit side is `None` (`ResultVoidString`'s `Ok`).
    pub fn result_payloads(&self, name: &str) -> Option<(Option<&str>, Option<&str>)> {
        let e = self.find_enum(name)?;
        if !e.generic_params.is_empty() || e.variants.len() != 2 {
            return None;
        }
        let side = |n: &str| -> Option<Option<&str>> {
            match &e.variants.iter().find(|v| v.name == n)?.kind {
                EnumVariantKind::Unit => Some(None),
                EnumVariantKind::Tuple(types) if types.len() == 1 => Some(Some(types[0].0.as_str())),
                _ => None,
            }
        };
        Some((side("Ok")?, side("Err")?))
    }

    /// The unit enums a callback answers with (`Update`): the return type of
    /// at least one callback typedef, every variant without a payload. Their
    /// first variant is the engine's answer for a skipped callback, which is
    /// what the bindings' "nothing to do" helpers answer as well.
    pub fn callback_return_unit_enums(&self) -> Vec<&EnumDef> {
        let returned: BTreeSet<&str> = self
            .callback_typedefs
            .iter()
            .filter_map(|cb| cb.return_type.as_deref())
            .map(str::trim)
            .collect();
        self.enums
            .iter()
            .filter(|e| returned.contains(e.name.as_str()))
            .filter(|e| {
                !e.is_union
                    && e.generic_params.is_empty()
                    && !e.variants.is_empty()
                    && e.variants.iter().all(|v| matches!(v.kind, EnumVariantKind::Unit))
            })
            .collect()
    }

    /// Find a type alias by name
    pub fn find_type_alias(&self, name: &str) -> Option<&TypeAliasDef> {
        if let Some(position) = self.fresh_index().and_then(|ix| ix.type_aliases.get(name)) {
            if let Some(found) = self.type_aliases.get(*position).filter(|t| t.name == name) {
                return Some(found);
            }
        } else if self.fresh_index().is_some() {
            return None;
        }
        self.type_aliases.iter().find(|t| t.name == name)
    }

    /// Whether `name` is a callback typedef of the IR.
    pub fn is_callback_typedef(&self, name: &str) -> bool {
        match self.fresh_index() {
            Some(ix) => ix.callback_typedefs.contains(name),
            None => self.callback_typedefs.iter().any(|c| c.name == name),
        }
    }

    /// Is `type_name` an aggregate that crosses the C ABI by value as a
    /// struct/union — i.e. something the `<fn>Byref` twins take by pointer
    /// and that an FFI without struct-by-value support (LuaJIT on x86-64,
    /// purego, ...) must route through those twins?
    ///
    /// True for every IR struct (including the `String`/`Vec`/`Option`-style
    /// wrapper structs and `RefAny`) and every data-carrying enum
    /// (`repr(C, u8)` tagged union). False for unit enums (a C `enum`, an
    /// int on the wire), type aliases (`GLuint` → u32), fn-pointer typedefs
    /// (`*CallbackType`, `*FnType`), primitives and anything the IR does not
    /// know. Callers pass the unprefixed IR name (`"Dom"`, not `"AzDom"`).
    ///
    /// This is THE predicate for "by-pointer in a Byref twin" — lang_c.rs,
    /// lang_rust.rs (which emit the twins) and every binding that calls them
    /// must agree on it, so none of them may re-derive it from the name.
    pub fn is_value_aggregate(&self, type_name: &str) -> bool {
        let name = type_name.trim();
        if self.is_callback_typedef(name) {
            return false;
        }
        if let Some(s) = self.find_struct(name) {
            return !matches!(s.category, TypeCategory::CallbackTypedef);
        }
        // Monomorphized generic aliases (`LayoutClearValue =
        // CssPropertyValue<LayoutClear>`, `PhysicalSizeU32`, ...) are real
        // structs / tagged unions on the wire even though they live in
        // `type_aliases`; only a monomorphized SimpleEnum is an int.
        if let Some(a) = self.find_type_alias(name) {
            if let Some(m) = &a.monomorphized_def {
                return !matches!(m.kind, MonomorphizedKind::SimpleEnum { .. });
            }
        }
        self.find_enum(name).is_some_and(|e| e.is_union)
    }

    /// The element type of a `Vec` (the `ptr` / `len` / `cap` / `destructor`
    /// layout): `ptr`'s pointee, e.g. `DomVec` -> `Dom`, `U8Vec` -> `u8`.
    pub fn vec_element(&self, type_name: &str) -> Option<&str> {
        let s = self.find_struct(type_name.trim())?;
        if s.category != TypeCategory::Vec {
            return None;
        }
        s.fields
            .iter()
            .find(|f| f.name == "ptr")
            .map(|f| f.type_name.as_str())
    }

    /// The element type of a borrowed slice (`VecRef` category, `*VecRef` /
    /// `*VecRefMut`). `ptr` is untyped (`c_void`) in api.json, so the element
    /// is the name's prefix resolved against the API: a type (`GLuintVecRef` ->
    /// `GLuint`, `TessellatedSvgNodeVecRef` -> `TessellatedSvgNode`) or,
    /// lowercased, a primitive (`U8VecRef` -> `u8`). `None` when the prefix
    /// names nothing the API knows (`RefstrVecRef`: `Refstr` is a Rust `&str`).
    pub fn vecref_element(&self, type_name: &str) -> Option<String> {
        let name = type_name.trim();
        let s = self.find_struct(name)?;
        if s.category != TypeCategory::VecRef {
            return None;
        }
        let prefix = name
            .strip_suffix("VecRefMut")
            .or_else(|| name.strip_suffix("VecRef"))?;
        if self.find_struct(prefix).is_some()
            || self.find_enum(prefix).is_some()
            || self.find_type_alias(prefix).is_some()
        {
            return Some(prefix.to_string());
        }
        let lower = prefix.to_ascii_lowercase();
        matches!(
            lower.as_str(),
            "u8" | "u16" | "u32" | "u64" | "usize" | "i8" | "i16" | "i32" | "i64" | "isize"
                | "f32" | "f64" | "bool"
        )
        .then_some(lower)
    }

    /// Get all trait functions (deepCopy, delete, partialEq, etc.)
    pub fn trait_functions(&self) -> impl Iterator<Item = &FunctionDef> {
        self.functions.iter().filter(|f| f.kind.is_trait_function())
    }
}

impl Default for CodegenIR {
    fn default() -> Self {
        Self::new()
    }
}

/// Reference to either a struct or enum definition
#[derive(Debug, Clone, Copy)]
pub enum TypeDef<'a> {
    Struct(&'a StructDef),
    Enum(&'a EnumDef),
}

impl<'a> TypeDef<'a> {
    pub fn name(&self) -> &str {
        match self {
            TypeDef::Struct(s) => &s.name,
            TypeDef::Enum(e) => &e.name,
        }
    }

    pub fn derives(&self) -> &[String] {
        match self {
            TypeDef::Struct(s) => &s.derives,
            TypeDef::Enum(e) => &e.derives,
        }
    }

    pub fn external_path(&self) -> Option<&str> {
        match self {
            TypeDef::Struct(s) => s.external_path.as_deref(),
            TypeDef::Enum(e) => e.external_path.as_deref(),
        }
    }
}

// ============================================================================
// Struct Definition
// ============================================================================

/// A struct definition from api.json
#[derive(Debug, Clone)]
pub struct StructDef {
    /// Type name without prefix (e.g., "Dom", "LayoutCallback")
    pub name: String,

    /// Documentation lines
    pub doc: Vec<String>,

    /// Struct fields
    pub fields: Vec<FieldDef>,

    /// External crate path (e.g., "azul_core::dom::Dom")
    pub external_path: Option<String>,

    /// Module this type belongs to
    pub module: String,

    /// Derive macros from api.json
    pub derives: Vec<String>,

    /// Whether derive was explicitly set (even if empty)
    /// When true and derives is empty, no auto-derives will be generated
    pub has_explicit_derive: bool,

    /// Traits with manual implementations (e.g., ["Clone", "Drop"])
    pub custom_impls: Vec<String>,

    /// Whether this is a boxed/heap-allocated type
    pub is_boxed: bool,

    /// Repr attribute (e.g., "C", "transparent")
    pub repr: Option<String>,

    /// Whether this type is safe to implement Send + Sync
    /// True for Vec-like types that use internal pointers but are semantically safe
    /// (like Rust's Vec<T> which is Send+Sync when T is)
    pub is_send_safe: bool,

    /// Generic type parameters (e.g., ["T"] for Option<T>)
    pub generic_params: Vec<String>,

    /// Trait capabilities computed from derives
    pub traits: TypeTraits,

    /// Type category for code generation
    /// Determines how this type is handled by language generators
    pub category: TypeCategory,

    // === C/C++ ordering fields (populated by analyze_dependencies pass) ===
    /// Types this struct depends on (field types, excluding primitives)
    /// Used by C/C++ backends for topological sorting
    pub dependencies: Vec<String>,

    /// Sort order for C/C++ output (lower = earlier)
    /// Computed by topological sort of dependencies
    pub sort_order: usize,

    /// Whether this type needs a forward declaration in C/C++
    /// True if the type is referenced before its definition
    pub needs_forward_decl: bool,

    /// If this is a callback wrapper struct, contains info about the wrapped callback
    /// A callback wrapper has:
    /// - A field with a callback_typedef type (the function pointer)
    /// - A "callable" field with type "OptionRefAny" (storage for the callable)
    pub callback_wrapper_info: Option<CallbackWrapperInfo>,
}

/// Does a struct with these field names (in declaration order) have the
/// field count of the FFI Vec layout?
///
/// The layout is `[ptr, len, cap, destructor]`, since 2026-09 followed by
/// `flags: u8` - a per-value byte `impl_vec!` gives every Vec type (bit 0
/// marks an `AzString` as a Fluent translation key). Both counts are
/// accepted, the fifth field only under that name. This is the ONE place an
/// emitter learns how many fields a Vec has; the field NAMES it relies on
/// (`ptr`, `len`, ...) it still checks itself.
#[must_use]
pub fn is_vec_field_count<'a, I>(field_names: I) -> bool
where
    I: IntoIterator<Item = &'a str>,
{
    let names: Vec<&str> = field_names.into_iter().collect();
    match names.len() {
        4 => true,
        5 => names[4] == "flags",
        _ => false,
    }
}

/// Information about a callback wrapper struct
///
/// Callback wrappers pair a function pointer (callback_typedef) with
/// optional data (OptionRefAny). In Python, the user passes a Py<PyAny>
/// callable, which gets stored in `callable`/`ctx` and invoked via a trampoline.
#[derive(Debug, Clone)]
pub struct CallbackWrapperInfo {
    /// The name of the callback_typedef this wrapper contains
    /// e.g., "VirtualViewCallbackType", "ButtonOnClickCallbackType"
    pub callback_typedef_name: String,

    /// The field name that holds the callback (usually "cb")
    pub callback_field_name: String,

    /// The field name that holds the context/callable (usually "ctx" or "callable")
    pub context_field_name: String,
}

/// Struct field definition
#[derive(Debug, Clone)]
pub struct FieldDef {
    /// Field name
    pub name: String,

    /// Field type (without prefix, e.g., "Dom", "Option<String>")
    pub type_name: String,

    /// Documentation
    pub doc: Option<String>,

    /// Whether this field is public
    pub is_public: bool,

    /// Reference kind (owned, ref, ref_mut, pointer)
    pub ref_kind: FieldRefKind,
}

/// Reference kind for struct fields
/// Maps to api.json's ref_kind field values
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FieldRefKind {
    /// `T` (by value)
    #[default]
    Owned,
    /// `&T` - immutable reference
    Ref,
    /// `&mut T` - mutable reference
    RefMut,
    /// `*const T` - const raw pointer
    Ptr,
    /// `*mut T` - mutable raw pointer
    PtrMut,
    /// `Box<T>` - owned heap pointer
    Boxed,
    /// `Option<Box<T>>` - optional owned heap pointer
    OptionBoxed,
}

// ============================================================================
// Enum Definition
// ============================================================================

/// An enum definition from api.json
#[derive(Debug, Clone)]
pub struct EnumDef {
    /// Type name without prefix (e.g., "LayoutAxis", "OptionDom")
    pub name: String,

    /// Documentation lines
    pub doc: Vec<String>,

    /// Enum variants
    pub variants: Vec<EnumVariantDef>,

    /// External crate path
    pub external_path: Option<String>,

    /// Module this type belongs to
    pub module: String,

    /// Derive macros
    pub derives: Vec<String>,

    /// Whether derive was explicitly set
    pub has_explicit_derive: bool,

    /// Whether this is a "union" enum (has data in variants)
    pub is_union: bool,

    /// Repr attribute
    pub repr: Option<String>,

    /// Whether this type is safe to implement Send + Sync
    /// True for Vec-like types that use internal pointers but are semantically safe
    pub is_send_safe: bool,

    /// Trait capabilities
    pub traits: TypeTraits,

    /// Generic type parameters (e.g., ["T"] for CssPropertyValue<T>)
    pub generic_params: Vec<String>,

    /// Type category for code generation
    /// Determines how this type is handled by language generators
    pub category: TypeCategory,

    // === C/C++ ordering fields (populated by analyze_dependencies pass) ===
    /// Types this enum depends on (variant payload types, excluding primitives)
    /// Used by C/C++ backends for topological sorting
    pub dependencies: Vec<String>,

    /// Sort order for C/C++ output (lower = earlier)
    /// Computed by topological sort of dependencies
    pub sort_order: usize,

    /// Whether this type needs a forward declaration in C/C++
    /// True if the type is referenced before its definition
    pub needs_forward_decl: bool,
}

/// Enum variant definition
#[derive(Debug, Clone)]
pub struct EnumVariantDef {
    /// Variant name (e.g., "None", "Some")
    pub name: String,

    /// Documentation
    pub doc: Option<String>,

    /// Variant kind (unit, tuple, or struct)
    pub kind: EnumVariantKind,
}

/// Kind of enum variant
#[derive(Debug, Clone)]
pub enum EnumVariantKind {
    /// Unit variant: `None`
    Unit,

    /// Tuple variant with (type_name, ref_kind) pairs: `Some(T)`, `Boxed(*mut T)`
    Tuple(Vec<(String, FieldRefKind)>),

    /// Struct variant with named fields: `Point { x: f32, y: f32 }`
    Struct(Vec<FieldDef>),
}

// ============================================================================
// Function Definition
// ============================================================================

/// A function definition
///
/// This includes:
/// - Regular methods and constructors from api.json
/// - Generated trait functions (_deepCopy, _delete, _partialEq, etc.)
#[derive(Debug, Clone)]
pub struct FunctionDef {
    /// C-ABI function name (e.g., "AzDom_new", "AzDom_deepCopy")
    pub c_name: String,

    /// Class this function belongs to (without prefix)
    pub class_name: String,

    /// Method name (e.g., "new", "deepCopy")
    pub method_name: String,

    /// Function kind
    pub kind: FunctionKind,

    /// Function arguments
    pub args: Vec<FunctionArg>,

    /// Return type (None for void)
    pub return_type: Option<String>,

    /// Function body from api.json (for InternalBindings mode)
    pub fn_body: Option<String>,

    /// Documentation
    pub doc: Vec<String>,

    /// Whether this function is const
    pub is_const: bool,

    /// Whether this function is unsafe
    pub is_unsafe: bool,
}

impl FunctionDef {
    /// Whether `arg` is the receiver `ir_builder` synthesises for `{"self": ...}`.
    pub fn is_receiver_arg(&self, arg: &FunctionArg) -> bool {
        arg.name == "self" || arg.name == receiver_arg_name(&self.class_name)
    }
}

/// The receiver's argument name: the class name in snake_case (`SvgPathElement` -> `svg_path_element`).
pub fn receiver_arg_name(class_name: &str) -> String {
    let mut name = String::new();
    for (i, c) in class_name.chars().enumerate() {
        if c.is_uppercase() {
            if i > 0 {
                name.push('_');
            }
            name.push(c.to_ascii_lowercase());
        } else {
            name.push(c);
        }
    }
    name
}

/// Kind of function
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FunctionKind {
    /// Constructor: `fn new(...) -> Self`
    Constructor,

    /// Instance method: `fn method(&self, ...) -> ...`
    Method,

    /// Mutable instance method: `fn method(&mut self, ...) -> ...`
    MethodMut,

    /// Static method: `fn static_method(...) -> ...`
    StaticMethod,

    // === Auto-generated trait functions ===
    /// Drop::drop: `fn _delete(&mut self)`
    Delete,

    /// Clone::clone: `fn _deepCopy(&self) -> Self`
    DeepCopy,

    /// PartialEq::eq: `fn _partialEq(&self, other: &Self) -> bool`
    PartialEq,

    /// PartialOrd::partial_cmp: `fn _partialCmp(&self, other: &Self) -> u8`
    PartialCmp,

    /// Ord::cmp: `fn _cmp(&self, other: &Self) -> u8`
    Cmp,

    /// Hash::hash: `fn _hash(&self) -> u64`
    Hash,

    /// Default::default: `fn _default() -> Self`
    Default,

    /// fmt::Debug: `fn _toDbgString(&self) -> AzString`
    DebugToString,

    /// Enum variant constructor: `fn EnumName_variantName(payload) -> EnumName`
    /// Generated automatically for each enum variant
    EnumVariantConstructor,
}

impl FunctionKind {
    /// Check if this is a trait-generated function that should be skipped in method generation
    /// (delete, partialEq, etc.)
    /// Note: Default is NOT skipped - it's generated as a static constructor
    /// Note: DeepCopy is NOT skipped - it's generated as clone() method
    pub fn is_trait_function(&self) -> bool {
        matches!(
            self,
            FunctionKind::Delete
                | FunctionKind::PartialEq
                | FunctionKind::PartialCmp
                | FunctionKind::Cmp
                | FunctionKind::Hash
                | FunctionKind::DebugToString
        )
    }

    /// A function api.json declares (constructor, static method, method), as
    /// opposed to a trait function or an enum-variant constructor the IR
    /// builder synthesises. Only these get the callback shadow C API (the raw /
    /// `WithCtx` / `Struct` exports).
    pub fn is_api_function(&self) -> bool {
        matches!(
            self,
            FunctionKind::Constructor
                | FunctionKind::StaticMethod
                | FunctionKind::Method
                | FunctionKind::MethodMut
        )
    }

    /// Check if this is a Default constructor (should be generated as static method)
    pub fn is_default_constructor(&self) -> bool {
        matches!(self, FunctionKind::Default)
    }

    /// Is this an entry point that an api.json `derive` list asks for?
    ///
    /// The union of the three predicates around it, minus `Delete`. It exists
    /// because the per-language `should_emit_function` filters exclude whole
    /// TYPE CATEGORIES for reasons that are about ordinary methods -- callback
    /// function pointers a managed binding cannot marshal, recursive layouts --
    /// and those reasons do not apply to `Az{T}_toDbgString(ptr) -> AzString`
    /// or `Az{T}_partialEq(a, b) -> bool`. Excluding those wholesale is how all
    /// 114 `*VecDestructor` types came to declare `Debug` in api.json, have the
    /// export in libazul, and name it in no binding at all.
    ///
    /// `Delete` is deliberately NOT included: no `derive` asks for a
    /// destructor, and handing a caller a free `delete` for a type they hold by
    /// value is a double-free waiting to happen.
    pub fn is_declared_capability(&self) -> bool {
        (self.is_trait_function() || self.is_clone_method() || self.is_default_constructor())
            && !matches!(self, FunctionKind::Delete)
    }

    /// Check if this is a DeepCopy method (should be generated as clone())
    pub fn is_clone_method(&self) -> bool {
        matches!(self, FunctionKind::DeepCopy)
    }

    /// Get the trait name for this function kind
    pub fn trait_name(&self) -> Option<&'static str> {
        match self {
            FunctionKind::Delete => Some("Drop"),
            FunctionKind::DeepCopy => Some("Clone"),
            FunctionKind::PartialEq => Some("PartialEq"),
            FunctionKind::PartialCmp => Some("PartialOrd"),
            FunctionKind::Cmp => Some("Ord"),
            FunctionKind::Hash => Some("Hash"),
            FunctionKind::Default => Some("Default"),
            FunctionKind::DebugToString => Some("Debug"),
            _ => None,
        }
    }

    /// Get the method suffix for C-ABI name
    pub fn c_suffix(&self) -> &'static str {
        match self {
            FunctionKind::Delete => "_delete",
            FunctionKind::DeepCopy => "_clone",
            FunctionKind::PartialEq => "_partialEq",
            FunctionKind::PartialCmp => "_partialCmp",
            FunctionKind::Cmp => "_cmp",
            FunctionKind::Hash => "_hash",
            FunctionKind::Default => "_createDefault",
            FunctionKind::DebugToString => "_toDbgString",
            _ => "",
        }
    }
}

/// Function argument
#[derive(Debug, Clone)]
pub struct FunctionArg {
    /// Argument name
    pub name: String,

    /// Argument type (without prefix)
    pub type_name: String,

    /// Reference kind
    pub ref_kind: ArgRefKind,

    /// Documentation
    pub doc: Option<String>,

    /// If this argument is a callback typedef type (e.g., CallbackType,
    /// ButtonOnClickCallbackType), this contains information about the callback for language
    /// generators.
    ///
    /// This is set when:
    /// - The argument type ends with "CallbackType"
    /// - The type is registered as a callback_typedef in api.json
    ///
    /// Python generator uses this to:
    /// 1. Accept `Py<PyAny>` callable instead of the function pointer
    /// 2. Generate trampoline code to invoke the Python callable
    /// 3. Wrap the callable in the callback wrapper struct (e.g., ButtonOnClickCallback)
    pub callback_info: Option<CallbackArgInfo>,
}

/// Information about a callback argument
///
/// When a function takes a callback typedef type (e.g., `callback: CallbackType`),
/// this struct contains the information needed for language generators to
/// properly handle the callback.
#[derive(Debug, Clone)]
pub struct CallbackArgInfo {
    /// The name of the callback typedef type (e.g., "CallbackType", "ButtonOnClickCallbackType")
    pub callback_typedef_name: String,

    /// The name of the callback wrapper struct (e.g., "Callback", "ButtonOnClickCallback")
    /// This is typically the typedef name with "Type" stripped: "ButtonOnClickCallbackType" →
    /// "ButtonOnClickCallback" Some wrappers use different conventions (e.g., "Callback" for
    /// "CallbackType" becomes "CoreCallback")
    pub callback_wrapper_name: String,

    /// The name of the trampoline function to use (e.g., "invoke_py_callback",
    /// "invoke_py_button_on_click_callback")
    pub trampoline_name: String,
}

/// Reference kind for function arguments
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArgRefKind {
    /// Owned: `arg: T`
    Owned,
    /// Reference: `arg: &T`
    Ref,
    /// Mutable reference: `arg: &mut T`
    RefMut,
    /// Pointer: `arg: *const T`
    Ptr,
    /// Mutable pointer: `arg: *mut T`
    PtrMut,
}

// ============================================================================
// Type Alias Definition
// ============================================================================

/// Type alias definition (e.g., `type GLenum = u32;`)
///
/// For generic type aliases like `CaretColorValue = CssPropertyValue<CaretColor>`,
/// the `monomorphized_def` field contains the instantiated enum/struct definition.
#[derive(Debug, Clone)]
pub struct TypeAliasDef {
    /// Alias name
    pub name: String,

    /// Target type (e.g., "u32" or "CssPropertyValue")
    pub target: String,

    /// Generic arguments for the target type (e.g., ["CaretColor"] for
    /// CssPropertyValue<CaretColor>)
    pub generic_args: Vec<String>,

    /// Documentation
    pub doc: Vec<String>,

    /// Module
    pub module: String,

    /// External path (from api.json "external" field)
    pub external_path: Option<String>,

    /// Trait capabilities (inherited from target type or explicit in api.json)
    pub traits: TypeTraits,

    // === C/C++ ordering fields (populated by analyze_dependencies pass) ===
    /// If this is a generic type alias, this contains the monomorphized enum definition
    /// For example, `CaretColorValue = CssPropertyValue<CaretColor>` becomes a concrete enum
    /// with variants like Auto, None, Inherit, Initial, Exact(CaretColor)
    pub monomorphized_def: Option<MonomorphizedTypeDef>,

    /// Types this alias depends on
    pub dependencies: Vec<String>,

    /// Sort order for C/C++ output
    pub sort_order: usize,
}

/// A monomorphized type definition created from a generic type alias
///
/// When a type alias points to a generic type (e.g., CssPropertyValue<T>),
/// we need to instantiate it with concrete types for C/C++ code generation.
#[derive(Debug, Clone)]
pub struct MonomorphizedTypeDef {
    /// The kind of monomorphized type (enum union, simple enum, or struct)
    pub kind: MonomorphizedKind,
}

/// The kind of monomorphized type
#[derive(Debug, Clone)]
pub enum MonomorphizedKind {
    /// A tagged union (enum with data in variants)
    /// Contains the tag enum name and the variants
    TaggedUnion {
        /// The repr attribute (e.g., "C, u8")
        repr: Option<String>,
        /// The variants of the enum
        variants: Vec<MonomorphizedVariant>,
    },
    /// A simple enum (no data in variants)
    SimpleEnum {
        repr: Option<String>,
        variants: Vec<String>,
    },
    /// A struct
    Struct { fields: Vec<FieldDef> },
}

/// A variant in a monomorphized tagged union
#[derive(Debug, Clone)]
pub struct MonomorphizedVariant {
    /// Variant name (e.g., "Auto", "Exact")
    pub name: String,
    /// Payload type if any (already substituted with concrete types)
    pub payload_type: Option<String>,
    /// Reference kind for payload (pointer types in variants like BoxOrStatic)
    pub payload_ref_kind: FieldRefKind,
}

// ============================================================================
// Constant Definition
// ============================================================================

/// Constant definition (e.g., `const GL_TRUE: GLboolean = 1;`)
#[derive(Debug, Clone)]
pub struct ConstantDef {
    /// Constant name
    pub name: String,

    /// Constant type
    pub type_name: String,

    /// Constant value (as string literal)
    pub value: String,

    /// Documentation
    pub doc: Vec<String>,

    /// Module
    pub module: String,
}

impl ConstantDef {
    /// The spelling a binding uses for this constant INSIDE the owning type's
    /// scope, where the class name is not already part of the identifier.
    ///
    /// Prefixed `AZ_`, never bare and never `GL_`. These are the OpenGL enum
    /// values, and a bare `TRUE`, `FALSE`, `NO_ERROR`, `RGB` or `DOMAIN` is an
    /// object-like macro in `<windows.h>` / `<math.h>` while every `GL_*` name
    /// is one in `<GL/gl.h>`. A macro ignores scope, so either spelling would
    /// rewrite the member's name and break any C++ translation unit that
    /// included such a header first. `AZ_` is defined by nothing.
    ///
    /// A binding whose constants already carry the class (`AzGlContextPtr_…`
    /// in C, Zig, Fortran and Pascal) is unambiguous already and keeps that.
    pub fn member_name(&self) -> String {
        let bare = self.name.split_once('_').map_or(self.name.as_str(), |(_, n)| n);
        format!("AZ_{bare}")
    }
}

// ============================================================================
// Callback Typedef Definition
// ============================================================================

/// Callback function pointer type definition
///
/// e.g., `type LayoutCallbackType = extern "C" fn(&mut RefAny, &LayoutCallbackInfo) -> StyledDom;`
#[derive(Debug, Clone)]
pub struct CallbackTypedefDef {
    /// Type name (e.g., "LayoutCallbackType")
    pub name: String,

    /// Function arguments
    pub args: Vec<FunctionArg>,

    /// Return type (None for void)
    pub return_type: Option<String>,

    /// Documentation
    pub doc: Vec<String>,

    /// Module
    pub module: String,

    /// External path (e.g., "azul_core::callbacks::LayoutCallbackType")
    pub external_path: Option<String>,

    /// The callback wrapper struct holding this typedef next to its
    /// `OptionRefAny` context (see [`StructDef::callback_wrapper_info`]), if
    /// exactly one does: the type a closure of this kind travels in. Linked by
    /// structure in `ir_builder::link_callback_wrappers`, never derived from
    /// the name.
    pub wrapper: Option<String>,

    // === C/C++ ordering fields (populated by analyze_dependencies pass) ===
    /// Types this callback depends on (argument types and return type, excluding primitives)
    /// Used by C/C++ backends for topological sorting
    pub dependencies: Vec<String>,

    /// Sort order for C/C++ output (lower = earlier)
    /// Computed by topological sort of dependencies
    pub sort_order: usize,
}

// ============================================================================
// Type Category (Central type classification)
// ============================================================================

/// Type category for code generation
///
/// This is the central type classification system that replaces all ad-hoc
/// checks with a single source of truth. Language generators use this to
/// determine how to handle each type.
///
/// The category is computed from api.json properties during IR building.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TypeCategory {
    /// Recursive types that cause "infinite size" errors
    /// These types are skipped entirely in Python (no wrapper, no methods)
    /// Examples: XmlNode, Xml, XmlNodeChildVec
    Recursive,

    /// VecRef types - raw pointer slice wrappers
    /// These need special trampolines and are skipped in Python for now
    /// Examples: U8VecRef, GLuintVecRef, Refstr
    VecRef,

    /// Primitive types and their type aliases
    /// Used directly without wrappers
    /// Examples: u8, f32, GLuint (alias for u32), c_void
    Primitive,

    /// String type - uses C-API directly with special conversion
    /// Has From<String>/Into<AzString> and PyO3 traits on C-API type
    /// No separate Python wrapper struct
    String,

    /// Vec types (U8Vec, StringVec, etc.) - use C-API directly
    /// Has special conversion traits
    /// No separate Python wrapper struct
    Vec,

    /// Option types (OptionDom, OptionString, etc.) - regular wrappers but
    /// with special isSome/isNone/unwrap/toStdOptional helpers in C++
    /// Detected by name prefix "Option" + sibling enum with Some/None variants
    Option,

    /// Result types (ResultCss_CssParseError, etc.) - regular wrappers but
    /// with special isOk/isErr/unwrap/toStdExpected helpers in C++
    /// Detected by name prefix "Result" + sibling enum with Ok/Err variants
    Result,

    /// RefAny type - opaque pointer to Python object
    /// Used for storing Python callables in callbacks
    /// No separate wrapper, uses C-API type directly
    RefAny,

    /// Callback typedef - raw function pointer type
    /// Examples: LayoutCallbackType, CallbackType
    /// Not directly usable from Python, needs trampoline
    CallbackTypedef,

    /// Callback+Data pair struct - callback field + RefAny data field
    /// Needs custom Python wrapper with PyObject storage
    /// Examples: Callback, VirtualViewCallback, LayoutCallback
    CallbackDataPair,

    /// Boxed/heap-allocated pointer wrapper
    /// Internal types, skipped in Python
    /// Examples: types with is_boxed_object: true
    Boxed,

    /// Generic template type (has type parameters)
    /// Cannot be instantiated directly in Python
    /// Examples: Option<T>, CssPropertyValue<T>
    GenericTemplate,

    /// Type alias that resolves to another type
    /// May generate a type alias or be skipped depending on target
    TypeAlias,

    /// Destructor/Clone callback types - internal use only
    /// Skipped in Python bindings
    DestructorOrClone,

    /// Regular struct or enum - gets full Python wrapper treatment
    /// - #[pyclass] wrapper struct with .inner field
    /// - From/Into impls for C-API conversion
    /// - #[pymethods] with transmute to external types
    #[default]
    Regular,
}

impl TypeCategory {
    /// Check if this type should get a Python wrapper struct
    /// Returns false for types that use C-API types directly
    pub fn needs_python_wrapper(&self) -> bool {
        matches!(self, TypeCategory::Regular | TypeCategory::CallbackDataPair)
    }

    /// Check if this type should be completely skipped in Python
    pub fn skip_in_python(&self) -> bool {
        matches!(
            self,
            TypeCategory::Recursive
                | TypeCategory::VecRef
                | TypeCategory::GenericTemplate
                | TypeCategory::DestructorOrClone
                | TypeCategory::CallbackTypedef
        )
    }

    /// Check if this is a callback-related type that needs trampolines
    pub fn is_callback_related(&self) -> bool {
        matches!(
            self,
            TypeCategory::CallbackTypedef | TypeCategory::CallbackDataPair
        )
    }

    /// Human-readable description for debugging
    pub fn description(&self) -> &'static str {
        match self {
            TypeCategory::Recursive => "recursive (infinite size)",
            TypeCategory::VecRef => "VecRef (raw slice pointer)",
            TypeCategory::Primitive => "primitive type",
            TypeCategory::String => "string type (AzString)",
            TypeCategory::Vec => "vec type (ptr/len/cap/destructor layout)",
            TypeCategory::Option => "option type (Some/None wrapper)",
            TypeCategory::Result => "result type (Ok/Err wrapper)",
            TypeCategory::RefAny => "RefAny (opaque callback data)",
            TypeCategory::CallbackTypedef => "callback typedef (fn pointer)",
            TypeCategory::CallbackDataPair => "callback+data pair",
            TypeCategory::Boxed => "boxed/heap pointer",
            TypeCategory::GenericTemplate => "generic template",
            TypeCategory::TypeAlias => "type alias",
            TypeCategory::DestructorOrClone => "destructor/clone callback",
            TypeCategory::Regular => "regular type",
        }
    }
}

// ============================================================================
// Type Traits (Computed from derives)
// ============================================================================

/// Trait capabilities for a type, computed from api.json derives
#[derive(Debug, Clone, Default)]
pub struct TypeTraits {
    /// Can be copied (implements Copy)
    pub is_copy: bool,

    /// Can be cloned (implements Clone or has _deepCopy)
    pub is_clone: bool,

    /// Clone should be derived (vs manual impl via custom_impls)
    pub clone_is_derived: bool,

    /// Can be compared for equality (implements PartialEq)
    pub is_partial_eq: bool,

    /// Can be fully compared for equality (implements Eq)
    pub is_eq: bool,

    /// Can be partially ordered (implements PartialOrd)
    pub is_partial_ord: bool,

    /// Can be fully ordered (implements Ord)
    pub is_ord: bool,

    /// Can be hashed (implements Hash)
    pub is_hash: bool,

    /// Has a default value (implements Default)
    pub is_default: bool,

    /// Can be debug-printed (implements Debug)
    pub is_debug: bool,

    /// Has a custom destructor
    pub has_custom_drop: bool,

    /// Can be serialized with serde
    pub is_serialize: bool,

    /// Can be deserialized with serde
    pub is_deserialize: bool,

    /// The engine declares the type `Send` by hand (`unsafe impl Send for X {}`): a handle that holds a
    /// raw pointer to state that is shared between threads on purpose
    pub is_send: bool,

    /// The engine declares the type `Sync` by hand
    pub is_sync: bool,
}

impl TypeTraits {
    /// Build from a list of derive names and custom_impls
    pub fn from_derives(derives: &[String], has_custom_drop: bool) -> Self {
        Self::from_derives_and_custom_impls(derives, &[], has_custom_drop)
    }

    /// Build from derives and custom_impls lists
    pub fn from_derives_and_custom_impls(
        derives: &[String],
        custom_impls: &[String],
        has_custom_drop: bool,
    ) -> Self {
        let mut traits = Self::default();
        traits.has_custom_drop = has_custom_drop;

        // First process derives - these are traits that should be auto-derived
        for derive in derives.iter() {
            match derive.as_str() {
                "Copy" => {
                    traits.is_copy = true;
                    traits.is_clone = true; // Copy implies Clone
                    traits.clone_is_derived = true;
                }
                "Clone" => {
                    traits.is_clone = true;
                    traits.clone_is_derived = true;
                }
                "PartialEq" => traits.is_partial_eq = true,
                "Eq" => {
                    traits.is_eq = true;
                    traits.is_partial_eq = true; // Eq implies PartialEq
                }
                "PartialOrd" => traits.is_partial_ord = true,
                "Ord" => {
                    traits.is_ord = true;
                    traits.is_partial_ord = true; // Ord implies PartialOrd
                }
                "Hash" => traits.is_hash = true,
                "Default" => traits.is_default = true,
                "Debug" => traits.is_debug = true,
                "Serialize" => traits.is_serialize = true,
                "Deserialize" => traits.is_deserialize = true,
                _ => {}
            }
        }

        // Then process custom_impls - these have manual implementations
        // Clone in custom_impls means the type has Clone but it's manually implemented
        for custom_impl in custom_impls.iter() {
            match custom_impl.as_str() {
                "Copy" => {
                    traits.is_copy = true;
                    traits.is_clone = true;
                    // A mirror of a `Copy` type derives `Clone` (`generate_struct` and `generate_enum` do it for
                    // every `Copy` type), so no `impl Clone` may be written beside it.
                    traits.clone_is_derived = true;
                }
                "Clone" => {
                    traits.is_clone = true;
                    // Don't set clone_is_derived - it's manually implemented
                }
                "PartialEq" => traits.is_partial_eq = true,
                "Eq" => {
                    traits.is_eq = true;
                    traits.is_partial_eq = true;
                }
                "PartialOrd" => traits.is_partial_ord = true,
                "Ord" => {
                    traits.is_ord = true;
                    traits.is_partial_ord = true;
                }
                "Hash" => traits.is_hash = true,
                "Default" => traits.is_default = true,
                "Debug" => traits.is_debug = true,
                "Serialize" => traits.is_serialize = true,
                "Deserialize" => traits.is_deserialize = true,
                "Send" => traits.is_send = true,
                "Sync" => traits.is_sync = true,
                _ => {}
            }
        }

        traits
    }

    /// Check if this type needs a _deepCopy function
    pub fn needs_deep_copy(&self) -> bool {
        self.is_clone && !self.is_copy
    }

    /// Check if this type needs a _delete function
    pub fn needs_delete(&self) -> bool {
        self.has_custom_drop || !self.is_copy
    }
}

#[cfg(test)]
#[path = "ir_test.rs"]
mod tests;
