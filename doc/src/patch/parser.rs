use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use ignore::WalkBuilder;
use syn::{
    visit::{self, Visit},
    ItemConst, ItemEnum, ItemFn, ItemImpl, ItemMacro, ItemMod, ItemStatic, ItemStruct, ItemTrait,
    ItemType,
};

/// A visitor that collects Rust symbols during parsing
pub struct SymbolCollector {
    crate_name: String,
    base_path: PathBuf,
    current_path: Vec<String>,
    symbols: BTreeMap<String, SymbolInfo>,
    current_file: PathBuf,
}

impl SymbolCollector {
    pub fn new(crate_name: &str, base_path: &Path) -> Self {
        Self {
            crate_name: crate_name.to_string(),
            base_path: base_path.to_path_buf(),
            current_path: Vec::new(),
            symbols: BTreeMap::new(),
            current_file: PathBuf::new(),
        }
    }

    pub fn get_symbols(&self) -> &BTreeMap<String, SymbolInfo> {
        &self.symbols
    }

    fn current_module_path(&self) -> Vec<String> {
        let rel_path = match self.current_file.strip_prefix(&self.base_path) {
            Ok(p) => p.to_path_buf(),
            Err(_) => return vec![self.crate_name.clone()],
        };

        let mut module_path = vec![self.crate_name.clone()];

        // Process path components
        let components: Vec<_> = rel_path.components().collect();
        for (i, comp) in components.iter().enumerate() {
            if let std::path::Component::Normal(name) = comp {
                let name_str = name.to_string_lossy();

                // Skip src directory
                if i == 0 && name_str == "src" {
                    continue;
                }

                // Handle special files
                if i == components.len() - 1 {
                    let file_name = name_str.to_string();
                    if file_name == "mod.rs" {
                        // mod.rs doesn't add to path
                        continue;
                    } else if file_name == "lib.rs" || file_name == "main.rs" {
                        // lib.rs and main.rs are the crate root
                        module_path = vec![self.crate_name.clone()];
                        continue;
                    } else if file_name.ends_with(".rs") {
                        // Regular .rs file, add without extension
                        let module_name = file_name.trim_end_matches(".rs");
                        module_path.push(module_name.to_string());
                    }
                } else {
                    // Directory name becomes a module
                    module_path.push(name_str.to_string());
                }
            }
        }

        module_path
    }

    /*
    fn add_symbol(&mut self, name: &str, symbol_type: SymbolType, doc: String) {
        // Base path from file location
        let mut path = self.current_module_path();

        // Add current traversal path for nested items
        for part in &self.current_path {
            path.push(part.clone());
        }

        // Add the item name
        path.push(name.to_string());
        let full_path = path.join("::");

        self.symbols.insert(
            full_path.clone(),
            SymbolInfo {
                identifier: name.to_string(),
                symbol_type,
                hover_text: doc,
                source_vertex_id: format!("{:?}", self.current_file),
                span_bytes: None, // Old add_symbol, span is None
            },
        );
    }
    */
    // New method to include span
    fn add_symbol_with_span(
        &mut self,
        name: &str,
        symbol_type: SymbolType,
        doc: String,
        span: Option<(usize, usize)>,
    ) {
        // Base path from file location
        let mut path = self.current_module_path();

        // Add current traversal path for nested items
        for part in &self.current_path {
            path.push(part.clone());
        }

        // Add the item name
        path.push(name.to_string());
        let full_path = path.join("::");

        self.symbols.insert(
            full_path.clone(),
            SymbolInfo {
                identifier: name.to_string(),
                symbol_type,
                hover_text: doc,
                source_vertex_id: format!("{:?}", self.current_file),
                span_lines: span, // Changed from span_bytes
            },
        );
    }

    // Helper to extract line numbers from syn::Span
    fn get_span_lines<T: syn::spanned::Spanned>(item: &T) -> Option<(usize, usize)> {
        let span = item.span();
        Some((span.start().line, span.end().line))
    }

    fn enter_module(&mut self, module_name: &str) {
        self.current_path.push(module_name.to_string());
    }

    fn exit_module(&mut self) {
        self.current_path.pop();
    }

    fn extract_doc(&self, attrs: &[syn::Attribute]) -> String {
        let mut doc = String::new();
        for attr in attrs {
            if attr.path().is_ident("doc") {
                if let Ok(meta) = attr.meta.require_name_value() {
                    if let syn::Expr::Lit(expr_lit) = &meta.value {
                        if let syn::Lit::Str(lit_str) = &expr_lit.lit {
                            let doc_line = lit_str.value();

                            // If docstring has a '#', only include content up to that
                            if let Some(idx) = doc_line.find('#') {
                                if !doc.is_empty() {
                                    doc.push('\n');
                                }
                                doc.push_str(doc_line[..idx].trim());
                                continue;
                            }

                            if !doc.is_empty() {
                                doc.push('\n');
                            }
                            doc.push_str(doc_line.trim());
                        }
                    }
                }
            }
        }
        doc
    }
}

impl<'ast> Visit<'ast> for SymbolCollector {
    fn visit_item_struct(&mut self, i: &'ast ItemStruct) {
        let doc = self.extract_doc(&i.attrs);
        let span = syn::spanned::Spanned::span(i);
        let span_bytes = span.start().line.checked_sub(1).and_then(|start_line| {
            span.end()
                .line
                .checked_sub(1)
                .map(|end_line| (start_line, end_line))
        });
        self.add_symbol_with_span(&i.ident.to_string(), SymbolType::Struct, doc, span_bytes);

        // Add fields
        if let syn::Fields::Named(fields) = &i.fields {
            for field in &fields.named {
                if let Some(ident) = &field.ident {
                    let field_doc = self.extract_doc(&field.attrs);
                    let field_span_bytes = Self::get_span_lines(field);

                    // Format field type if available
                    let mut hover_text = field_doc.clone(); // Clone field_doc as it's used later by
                                                            // itself
                    if let syn::Type::Path(type_path) = &field.ty {
                        if let Some(segment) = type_path.path.segments.last() {
                            hover_text = format!("{} (type: {})", field_doc, segment.ident);
                        }
                    }
                    // Need to construct the full path for the field before calling
                    // add_symbol_with_span
                    let mut field_path_parts = self.current_module_path();
                    for part in &self.current_path {
                        field_path_parts.push(part.clone());
                    }
                    field_path_parts.push(i.ident.to_string());
                    // field_path_parts.push(ident.to_string()); // add_symbol_with_span will add
                    // the ident

                    // Temporarily change current_path for add_symbol_with_span to correctly build
                    // the field's full path
                    let original_current_path = self.current_path.clone();
                    let mut temp_path = self.current_path.clone();
                    temp_path.push(i.ident.to_string());
                    self.current_path = temp_path;

                    self.add_symbol_with_span(
                        ident.to_string().as_str(),
                        SymbolType::Field,
                        hover_text,
                        field_span_bytes,
                    );

                    self.current_path = original_current_path; // Restore current_path
                }
            }
        }

        visit::visit_item_struct(self, i);
    }

    fn visit_item_enum(&mut self, i: &'ast ItemEnum) {
        let doc = self.extract_doc(&i.attrs);
        let span_bytes = Self::get_span_lines(i);
        self.add_symbol_with_span(&i.ident.to_string(), SymbolType::Enum, doc, span_bytes);

        // Add variants
        for variant in &i.variants {
            let variant_doc = self.extract_doc(&variant.attrs);
            let variant_span_bytes = Self::get_span_lines(variant);

            // Temporarily change current_path for add_symbol_with_span to correctly build the
            // variant's full path
            let original_current_path = self.current_path.clone();
            let mut temp_path = self.current_path.clone();
            temp_path.push(i.ident.to_string());
            self.current_path = temp_path;

            self.add_symbol_with_span(
                variant.ident.to_string().as_str(),
                SymbolType::Variant,
                variant_doc,
                variant_span_bytes,
            );

            self.current_path = original_current_path; // Restore current_path
        }

        visit::visit_item_enum(self, i);
    }

    fn visit_item_fn(&mut self, i: &'ast ItemFn) {
        let doc = self.extract_doc(&i.attrs);

        // First parameter being &self or &mut self indicates a method
        let is_method = i
            .sig
            .inputs
            .iter()
            .next()
            .is_some_and(|arg| matches!(arg, syn::FnArg::Receiver(_)));

        let symbol_type = if is_method {
            SymbolType::Method
        } else {
            SymbolType::Function
        };

        // Capture function signature with arguments
        let mut signature = String::new();

        // Check if function is async
        let is_async = i.sig.asyncness.is_some();
        if is_async {
            signature.push_str("async ");
        }

        signature.push_str("fn ");
        signature.push_str(&i.sig.ident.to_string());
        signature.push('(');

        // Add function arguments
        for (idx, input) in i.sig.inputs.iter().enumerate() {
            if idx > 0 {
                signature.push_str(", ");
            }

            match input {
                syn::FnArg::Receiver(r) => {
                    if r.reference.is_some() {
                        signature.push('&');
                        if let Some(lt) = &r.lifetime() {
                            signature.push('\'');
                            signature.push_str(&lt.ident.to_string());
                            signature.push(' ');
                        }
                        if r.mutability.is_some() {
                            signature.push_str("mut ");
                        }
                    } else if r.mutability.is_some() {
                        signature.push_str("mut ");
                    }
                    signature.push_str("self");
                }
                syn::FnArg::Typed(pat_type) => {
                    if let syn::Pat::Ident(pat_ident) = &*pat_type.pat {
                        signature.push_str(&pat_ident.ident.to_string());
                        signature.push_str(": ");

                        // Add type information
                        let type_str = match &*pat_type.ty {
                            syn::Type::Path(type_path) => {
                                if let Some(segment) = type_path.path.segments.last() {
                                    segment.ident.to_string()
                                } else {
                                    "unknown".to_string()
                                }
                            }
                            syn::Type::Reference(type_ref) => {
                                let mut ref_str = String::from("&");
                                if type_ref.mutability.is_some() {
                                    ref_str.push_str("mut ");
                                }
                                if let syn::Type::Path(type_path) = &*type_ref.elem {
                                    if let Some(segment) = type_path.path.segments.last() {
                                        ref_str.push_str(&segment.ident.to_string());
                                    } else {
                                        ref_str.push_str("unknown");
                                    }
                                } else {
                                    ref_str.push_str("unknown");
                                }
                                ref_str
                            }
                            _ => "unknown".to_string(),
                        };

                        signature.push_str(&type_str);
                    }
                }
            }
        }

        signature.push(')');

        // Add return type if not unit
        if let syn::ReturnType::Type(_, return_type) = &i.sig.output {
            signature.push_str(" -> ");
            let return_str = match &**return_type {
                syn::Type::Path(type_path) => {
                    if let Some(segment) = type_path.path.segments.last() {
                        segment.ident.to_string()
                    } else {
                        "unknown".to_string()
                    }
                }
                _ => "unknown".to_string(),
            };
            signature.push_str(&return_str);
        }

        // Add attributes to hover text
        let hover_text = format!("{}\nSignature: {}", doc, signature);
        let span_bytes = Self::get_span_lines(i);
        self.add_symbol_with_span(
            &i.sig.ident.to_string(),
            symbol_type,
            hover_text,
            span_bytes,
        );
        visit::visit_item_fn(self, i);
    }

    fn visit_impl_item_fn(&mut self, i: &'ast syn::ImplItemFn) {
        let doc = self.extract_doc(&i.attrs);
        let span_bytes = Self::get_span_lines(i);

        // Capture function signature
        let mut signature = String::new();

        // Check if function is async
        let is_async = i.sig.asyncness.is_some();
        if is_async {
            signature.push_str("async ");
        }

        signature.push_str("fn ");
        signature.push_str(&i.sig.ident.to_string());
        signature.push('(');

        // Add function arguments
        for (idx, input) in i.sig.inputs.iter().enumerate() {
            if idx > 0 {
                signature.push_str(", ");
            }

            match input {
                syn::FnArg::Receiver(r) => {
                    if r.reference.is_some() {
                        signature.push('&');
                        if let Some(lt) = &r.lifetime() {
                            signature.push('\'');
                            signature.push_str(&lt.ident.to_string());
                            signature.push(' ');
                        }
                        if r.mutability.is_some() {
                            signature.push_str("mut ");
                        }
                    } else if r.mutability.is_some() {
                        signature.push_str("mut ");
                    }
                    signature.push_str("self");
                }
                syn::FnArg::Typed(pat_type) => {
                    // Same type handling as in visit_item_fn
                    if let syn::Pat::Ident(pat_ident) = &*pat_type.pat {
                        signature.push_str(&pat_ident.ident.to_string());
                        signature.push_str(": ");

                        // Type extraction (same as in visit_item_fn)
                        let type_str = match &*pat_type.ty {
                            syn::Type::Path(type_path) => {
                                if let Some(segment) = type_path.path.segments.last() {
                                    segment.ident.to_string()
                                } else {
                                    "unknown".to_string()
                                }
                            }
                            syn::Type::Reference(type_ref) => {
                                let mut ref_str = String::from("&");
                                if type_ref.mutability.is_some() {
                                    ref_str.push_str("mut ");
                                }
                                if let syn::Type::Path(type_path) = &*type_ref.elem {
                                    if let Some(segment) = type_path.path.segments.last() {
                                        ref_str.push_str(&segment.ident.to_string());
                                    } else {
                                        ref_str.push_str("unknown");
                                    }
                                } else {
                                    ref_str.push_str("unknown");
                                }
                                ref_str
                            }
                            _ => "unknown".to_string(),
                        };

                        signature.push_str(&type_str);
                    }
                }
            }
        }

        signature.push(')');

        // Return type handling
        if let syn::ReturnType::Type(_, return_type) = &i.sig.output {
            signature.push_str(" -> ");
            let return_str = match &**return_type {
                syn::Type::Path(type_path) => {
                    if let Some(segment) = type_path.path.segments.last() {
                        segment.ident.to_string()
                    } else {
                        "unknown".to_string()
                    }
                }
                _ => "unknown".to_string(),
            };
            signature.push_str(&return_str);
        }

        let hover_text = format!("{}\nSignature: {}", doc, signature);

        // Add method to symbol map with proper type
        self.add_symbol_with_span(
            &i.sig.ident.to_string(),
            SymbolType::Method,
            hover_text,
            span_bytes,
        );

        // Continue visiting nested items
        visit::visit_impl_item_fn(self, i);
    }

    fn visit_item_trait(&mut self, i: &'ast ItemTrait) {
        let doc = self.extract_doc(&i.attrs);
        let span_bytes = Self::get_span_lines(i);
        self.add_symbol_with_span(&i.ident.to_string(), SymbolType::Trait, doc, span_bytes);

        self.enter_module(&i.ident.to_string());
        visit::visit_item_trait(self, i);
        self.exit_module();
    }

    fn visit_item_impl(&mut self, i: &'ast ItemImpl) {
        // Get the type name for the impl
        let type_name = match &*i.self_ty {
            syn::Type::Path(type_path) => {
                if let Some(segment) = type_path.path.segments.last() {
                    segment.ident.to_string()
                } else {
                    "Unknown".to_string()
                }
            }
            _ => "Unknown".to_string(),
        };

        // Store original path components
        let original_path = self.current_path.clone();

        // Use the type name directly rather than "impl Type"
        self.enter_module(&type_name);

        // Visit all impl items
        visit::visit_item_impl(self, i);

        // Restore the original path
        self.current_path = original_path;
    }

    fn visit_item_const(&mut self, i: &'ast ItemConst) {
        let doc = self.extract_doc(&i.attrs);
        let span_bytes = Self::get_span_lines(i);
        self.add_symbol_with_span(&i.ident.to_string(), SymbolType::Const, doc, span_bytes);
        visit::visit_item_const(self, i);
    }

    fn visit_item_static(&mut self, i: &'ast ItemStatic) {
        let doc = self.extract_doc(&i.attrs);
        let span_bytes = Self::get_span_lines(i);
        self.add_symbol_with_span(&i.ident.to_string(), SymbolType::Static, doc, span_bytes);
        visit::visit_item_static(self, i);
    }

    fn visit_item_mod(&mut self, i: &'ast ItemMod) {
        let doc = self.extract_doc(&i.attrs);
        let span_bytes = Self::get_span_lines(i);
        self.add_symbol_with_span(&i.ident.to_string(), SymbolType::Module, doc, span_bytes);

        if let Some(content) = &i.content {
            self.enter_module(&i.ident.to_string());

            for item in &content.1 {
                visit::visit_item(self, item);
            }

            self.exit_module();
        }
    }

    fn visit_item_type(&mut self, i: &'ast ItemType) {
        let doc = self.extract_doc(&i.attrs);
        let span_bytes = Self::get_span_lines(i);
        self.add_symbol_with_span(&i.ident.to_string(), SymbolType::TypeAlias, doc, span_bytes);
        visit::visit_item_type(self, i);
    }

    fn visit_item_macro(&mut self, i: &'ast ItemMacro) {
        let doc = self.extract_doc(&i.attrs);
        let name = i
            .ident
            .as_ref()
            .map_or("unnamed_macro".to_string(), |id| id.to_string());
        let span_bytes = Self::get_span_lines(i);
        self.add_symbol_with_span(&name, SymbolType::Macro, doc, span_bytes);
        visit::visit_item_macro(self, i);
    }
}

/// Determine crate name from Cargo.toml
fn get_crate_name(project_root: &Path) -> String {
    let cargo_path = project_root.join("Cargo.toml");
    if let Ok(content) = fs::read_to_string(cargo_path) {
        if let Some(name_line) = content.lines().find(|line| line.trim().starts_with("name")) {
            if let Some(equals_pos) = name_line.find('=') {
                let name = name_line[equals_pos + 1..]
                    .trim()
                    .trim_matches('"')
                    .trim_matches('\'');
                // Convert hyphens to underscores for Rust crate naming
                return name.replace('-', "_");
            }
        }
    }
    // Default name
    "crate".to_string()
}

/// Symbol types we can identify
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Clone)]
pub enum SymbolType {
    Struct,
    Enum,
    Function,
    Trait,
    Impl,
    Const,
    Static,
    Module,
    Field,
    Variant,
    Method,
    TypeAlias,
    Macro,
    Crate,
    Unknown(String),
}

/// Information about a symbol
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Clone)]
pub struct SymbolInfo {
    pub identifier: String,
    pub symbol_type: SymbolType,
    pub hover_text: String,
    pub source_vertex_id: String,
    pub span_lines: Option<(usize, usize)>, // Changed from span_bytes to span_lines (line numbers)
}

/// A hierarchical representation of symbols
#[derive(Debug, Clone)]
pub enum SymbolNode {
    EnumVariant {
        name: String,
        doc: String,
    },
    Field {
        name: String,
        doc: String,
    },
    Function {
        name: String,
        signature: String,
        doc: String,
    },
    Leaf {
        name: String,
        symbol_type: SymbolType,
        doc: String,
    },
}

/// Symbol hierarchy
#[derive(Debug, Default)]
pub struct SymbolHierarchy {
    symbols: BTreeMap<String, BTreeMap<String, SymbolNode>>,
}

impl SymbolHierarchy {
    pub fn new() -> Self {
        Self {
            symbols: BTreeMap::new(),
        }
    }

    pub fn add_symbol(&mut self, path: &str, symbol_type: &SymbolType, doc: &str) {
        let parts: Vec<&str> = path.rsplitn(2, "::").collect();

        // Extract name and parent path
        let (name, _parent) = match parts.len() {
            1 => (parts[0], ""),
            _ => (parts[0], parts[1]),
        };

        // For enum variants, extract the parent enum path
        if matches!(symbol_type, SymbolType::Variant) {
            if let Some(enum_path) = extract_parent_enum(path, name) {
                // let doc = extract_doc_comment(doc); // Original doc parameter used below for
                // SymbolNode::Leaf
                self.symbols
                    .entry("ENUMS".to_string())
                    .or_default()
                    .entry(enum_path.to_string())
                    .or_insert_with(|| SymbolNode::Leaf {
                        name: enum_path.to_string(),
                        symbol_type: SymbolType::Enum,
                        doc: extract_doc_comment(doc), // Use extracted doc for the enum leaf
                    });

                // Add variant to enum
                return;
            }
        }

        // For other symbols
        let category = format!("{:?}S", symbol_type).to_uppercase();

        match symbol_type {
            SymbolType::Function => {
                let signature = extract_function_signature(doc); // doc is the original hover_text
                                                                 // here
                let extracted_doc = extract_doc_comment(doc); // This is the actual doc part
                self.symbols
                    .entry(category)
                    .or_default()
                    .entry(path.to_string())
                    .or_insert_with(|| SymbolNode::Function {
                        name: name.to_string(),
                        signature,
                        doc: extracted_doc,
                    });
            }
            SymbolType::Field => {
                if let Some(_struct_path) = extract_parent_struct(path, name) {
                    // _struct_path unused
                    let _extracted_doc = extract_doc_comment(doc); // doc is original hover_text,
                                                                   // _extracted_doc is unused
                                                                   // Add field to struct
                }
            }
            _ => {
                let extracted_doc = extract_doc_comment(doc); // doc is original hover_text
                self.symbols
                    .entry(category)
                    .or_default()
                    .entry(path.to_string())
                    .or_insert_with(|| SymbolNode::Leaf {
                        name: name.to_string(),
                        symbol_type: symbol_type.clone(),
                        doc: extracted_doc,
                    });
            }
        }
    }

    pub fn format(&self) -> String {
        let mut result = String::new();
        result.push_str("crate lsp: Found symbols\n");

        for (category, symbols) in &self.symbols {
            if symbols.is_empty() {
                continue;
            }

            result.push_str(&format!("{}:\n", category));

            for (path, node) in symbols {
                match node {
                    SymbolNode::Leaf { doc, .. } => {
                        result.push_str(&format!("  {}", path));
                        if !doc.is_empty() {
                            result.push_str(&format!(" /* {} */", doc));
                        }
                        result.push('\n');
                    }
                    SymbolNode::Function { signature, doc, .. } => {
                        result.push_str(&format!("  {}: {}", path, signature));
                        if !doc.is_empty() {
                            result.push_str(&format!(" /* {} */", doc));
                        }
                        result.push('\n');
                    }
                    // Handle other node types
                    _ => {}
                }
            }

            result.push('\n');
        }

        result
    }
}

fn extract_parent_enum(path: &str, _variant_name: &str) -> Option<String> {
    // Logic to extract parent enum path from a variant path
    path.rsplit_once("::").map(|x| x.0).map(|s| s.to_string())
}

fn extract_parent_struct(path: &str, _field_name: &str) -> Option<String> {
    // Logic to extract parent struct path from a field path
    path.rsplit_once("::").map(|x| x.0).map(|s| s.to_string())
}

/// Parse a single Rust file and collect symbols
fn parse_file(path: &Path, collector: &mut SymbolCollector) -> Result<(), String> {
    let content = fs::read_to_string(path)
        .map_err(|e| format!("Failed to read file {}: {}", path.display(), e))?;

    collector.current_file = path.to_path_buf();

    let syntax = syn::parse_file(&content)
        .map_err(|e| format!("Failed to parse file {}: {}", path.display(), e))?;

    collector.visit_file(&syntax);

    Ok(())
}

/// Walk through a directory and parse all Rust files
pub fn parse_directory(dir_path: &Path) -> Result<BTreeMap<String, SymbolInfo>, String> {
    let crate_name = get_crate_name(dir_path);
    let mut collector = SymbolCollector::new(&crate_name, dir_path);

    let walker = WalkBuilder::new(dir_path)
        .hidden(false)
        .git_ignore(true)
        .git_global(true)
        .build();

    for result in walker {
        match result {
            Ok(entry) => {
                let path = entry.path();

                if path.extension().is_some_and(|ext| ext == "rs") {
                    if let Err(e) = parse_file(path, &mut collector) {
                        eprintln!("Error processing {}: {}", path.display(), e);
                    }
                }
            }
            Err(e) => {
                eprintln!("Error walking directory: {}", e);
            }
        }
    }

    Ok(collector.get_symbols().clone())
}

/// Extracts documentation from hover text
fn extract_doc_comment(hover_text: &str) -> String {
    // Check for documentation after --- marker
    if let Some(doc_section) = hover_text.split("---").nth(1) {
        return doc_section.trim().to_string();
    }
    String::new()
}

/// Extract all rust code blocks from markdown
fn extract_all_rust_code_blocks(markdown: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut remaining = markdown;

    while let Some(start_marker_pos) = remaining.find("```rust") {
        let after_marker = &remaining[start_marker_pos + 7..]; // Skip "```rust"

        // Skip to end of line (past any additional markers)
        let code_start = after_marker.find('\n').map(|i| i + 1).unwrap_or(0);
        let code_content = &after_marker[code_start..];

        // Find the closing ```
        if let Some(end_pos) = code_content.find("```") {
            let code = code_content[..end_pos].trim().to_string();
            blocks.push(code);
            remaining = &code_content[end_pos + 3..];
        } else {
            break;
        }
    }

    // Also check for ```rs blocks
    remaining = markdown;
    while let Some(start_marker_pos) = remaining.find("```rs\n") {
        let after_marker = &remaining[start_marker_pos + 6..]; // Skip "```rs\n"

        if let Some(end_pos) = after_marker.find("```") {
            let code = after_marker[..end_pos].trim().to_string();
            blocks.push(code);
            remaining = &after_marker[end_pos + 3..];
        } else {
            break;
        }
    }

    blocks
}

/// Extracts function signature from hover text
fn extract_function_signature(hover_text: &str) -> String {
    // Get the second code block if available (first is usually namespace)
    let blocks = extract_all_rust_code_blocks(hover_text);
    if blocks.len() > 1 {
        return blocks[1].clone();
    }
    String::new()
}

