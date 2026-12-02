//! FreeBASIC codegen printer targeting `azul.bi` (`doc/src/codegen/v2/lang_freebasic`).
//!
//! Uses [`super::linear`] for `Dim`-allocated array temporaries on `Vec` values and
//! emits `Type<..>(..)` struct literals and `CssStr` helpers. `azul.bi` omits
//! `CssPropertyValue<T>` aliases (so hand-built `CssProperty` unions cannot be
//! emitted), and library/window entry points redeclare raw C pointer signatures.

use alloc::{
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};

use core::fmt::Write;

use super::linear::{item_blocker, linear_comments, lower_to_statements, LinearSyntax};
use crate::codegen::{
    ir::{snake_to_lower_camel, ComponentSpec, EnumShape, Expr, Ident, Item, LibrarySpec, Module, Prim},
    lang::{dom::one_line, module_any, variant_ctor_method, ConcatPart},
    CodegenBackend, GeneratedFile,
};

/// The `FreeBASIC` printer.
#[derive(Debug, Copy, Clone, Default)]
pub struct FreeBasic;

/// `is_freebasic_reserved` of `lang_freebasic/mod.rs`, plus the built-in
/// statements and functions a parameter name would shadow.
static RESERVED: &[&str] = &[
    "any", "as", "asm", "byref", "byte", "byval", "call", "case", "cdecl", "common", "const",
    "constructor", "continue", "data", "declare", "destructor", "dim", "do", "double", "else",
    "elseif", "end", "enum", "exit", "export", "extends", "extern", "field", "for", "function",
    "goto", "if", "imageof", "imp", "implements", "import", "include", "inherits", "input",
    "integer", "is", "let", "lib", "long", "longint", "loop", "mod", "namespace", "new", "next",
    "not", "object", "on", "open", "operator", "option", "or", "out", "pascal", "pointer",
    "preserve", "print", "private", "property", "protected", "ptr", "public", "redim", "ref",
    "return", "select", "shared", "short", "single", "static", "step", "stop", "string", "sub",
    "then", "to", "type", "ubyte", "uinteger", "ulong", "ulongint", "ushort", "union", "until",
    "var", "virtual", "wend", "while", "with", "xor", "zstring", "name", "len", "str", "val",
    "left", "right", "mid", "color", "width", "line", "window", "screen", "draw", "time", "date",
    "timer",
];

/// A parameter's `FreeBASIC` name (a reserved word gets a `_`).
fn fb_param(name: &Ident) -> String {
    let s = name.lower_camel();
    if RESERVED.contains(&s.to_ascii_lowercase().as_str()) {
        format!("{s}_")
    } else {
        s
    }
}

fn apply(f: &str, args: &[String]) -> String {
    format!("{f}({})", args.join(", "))
}

/// A BASIC string expression: printable ASCII in quotes (`"` doubled),
/// other bytes joined in as `Chr(n)`.
pub(crate) fn basic_string(s: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut run = String::new();
    for b in s.bytes() {
        if (0x20..0x7f).contains(&b) {
            if b == b'"' {
                run.push_str("\"\"");
            } else {
                run.push(char::from(b));
            }
        } else {
            if !run.is_empty() || parts.is_empty() {
                parts.push(format!("\"{run}\""));
                run.clear();
            }
            parts.push(format!("Chr({b})"));
        }
    }
    if !run.is_empty() || parts.is_empty() {
        parts.push(format!("\"{run}\""));
    }
    parts.join(" & ")
}

impl LinearSyntax for FreeBasic {
    fn int(&self, value: i128, _ty: Prim) -> String {
        value.to_string()
    }

    fn float(&self, text: &str, _ty: Prim) -> String {
        text.to_string()
    }

    fn boolean(&self, b: bool) -> String {
        String::from(if b { "1" } else { "0" })
    }

    fn clike(&self, ty: &str, variant: &str) -> String {
        format!("Az{ty}_{variant}")
    }

    fn type_name(&self, ty: &str) -> String {
        format!("Az{ty}")
    }

    fn array_type(&self, elem: &str, n: usize) -> String {
        format!("ARRAY {} Az{elem}", n.saturating_sub(1))
    }

    fn call(&self, target: &str, class: &str, method: &str, args: &[String]) -> Vec<String> {
        let e = self.call_expr(class, method, args).unwrap_or_default();
        vec![format!("{target} = {e}")]
    }

    fn variant_call(&self, target: &str, ty: &str, variant: &str, args: &[String]) -> Vec<String> {
        let e = self.variant_expr(ty, variant, args).unwrap_or_default();
        vec![format!("{target} = {e}")]
    }

    fn union(
        &self,
        target: &str,
        _ty: &str,
        _variant: &str,
        tag: usize,
        _payload: Option<&str>,
    ) -> Vec<String> {
        // unreachable: `limitation` rejects every hand-built union
        vec![format!("{target}.tag = {tag}")]
    }

    fn set_field(&self, target: &str, _ty: &str, field: &str, value: &str) -> String {
        format!("{target}.{field} = {value}")
    }

    fn set_elem(&self, arr: &str, index: usize, value: &str) -> String {
        format!("{arr}({index}) = {value}")
    }

    fn vec_from_array(&self, target: &str, ty: &str, elem: &str, arr: &str, count: &str) -> Vec<String> {
        let e = self.vec_expr(ty, elem, arr, count).unwrap_or_default();
        vec![format!("{target} = {e}")]
    }

    fn vec_empty(&self, target: &str, ty: &str) -> Vec<String> {
        vec![format!("{target} = Az{ty}_create()")]
    }

    fn string(&self, target: &str, s: &str) -> Vec<String> {
        vec![format!("{target} = CssStr({})", basic_string(s))]
    }

    fn limitation(&self, e: &Expr) -> Option<String> {
        match e {
            Expr::Variant {
                ty,
                shape: EnumShape::Generic { .. } | EnumShape::TaggedShadowed,
                ..
            } => Some(format!(
                "azul.bi declares no type for `{ty}` (or for the CssPropertyValue<T> in its \
                 payload)"
            )),
            Expr::Float { text, .. } if text == "nan" || text.ends_with("inf") => {
                Some("NaN / infinity has no FreeBASIC literal".to_string())
            }
            _ => None,
        }
    }

    fn call_expr(&self, class: &str, method: &str, args: &[String]) -> Option<String> {
        Some(apply(&format!("Az{class}_{}", snake_to_lower_camel(method)), args))
    }

    fn variant_expr(&self, ty: &str, variant: &str, args: &[String]) -> Option<String> {
        Some(apply(&format!("Az{ty}_{}", variant_ctor_method(variant)), args))
    }

    fn struct_expr(&self, ty: &str, fields: &[(String, String)]) -> Option<String> {
        let values: Vec<&str> = fields.iter().map(|(_, v)| v.as_str()).collect();
        Some(format!("Type<Az{ty}>({})", values.join(", ")))
    }

    fn string_expr(&self, s: &str) -> Option<String> {
        Some(format!("CssStr({})", basic_string(s)))
    }

    fn vec_expr(&self, ty: &str, _elem: &str, arr: &str, count: &str) -> Option<String> {
        Some(format!("Az{ty}_copyFromPtr(@{arr}(0), {count})"))
    }

    fn vec_empty_expr(&self, ty: &str) -> Option<String> {
        Some(format!("Az{ty}_create()"))
    }

    fn dom_limitation(&self) -> Option<&'static str> {
        None
    }

    fn param_expr(&self, name: &Ident) -> Option<String> {
        Some(format!("CssStr({})", fb_param(name)))
    }

    /// `CssStr("by " & author)`.
    fn concat_expr(&self, parts: &[ConcatPart<'_>]) -> Option<String> {
        Some(format!("CssStr({})", fb_joined(parts)))
    }

    fn item_call_limitation(&self) -> Option<&'static str> {
        None
    }

    /// A `FreeBASIC` `String`: a literal, a parameter passed on, or
    /// `"by " & author`.
    fn native_string_arg(&self, parts: &[ConcatPart<'_>]) -> String {
        fb_joined(parts)
    }

    /// `RenderCard("Hi", title)`: another function of the file (defined
    /// above it: the module lists callees first).
    fn item_call_expr(&self, item: &Ident, _params: &[Ident], args: &[String]) -> Option<String> {
        Some(apply(&fn_name_of(item), args))
    }
}

/// A BASIC string expression joined from `parts` (`"by " & author`).
fn fb_joined(parts: &[ConcatPart<'_>]) -> String {
    if parts.is_empty() {
        return basic_string("");
    }
    parts
        .iter()
        .map(|p| match p {
            ConcatPart::Lit(s) => basic_string(s),
            ConcatPart::Param(i) => fb_param(i),
        })
        .collect::<Vec<_>>()
        .join(" & ")
}

/// `ByRef title As Const String = "Hello", ..`.
fn params_decl(item: &Item) -> String {
    item.params
        .iter()
        .map(|p| {
            let name = fb_param(&p.name);
            if p.ty != "String" {
                return format!("ByVal {name} As Az{}", p.ty);
            }
            match &p.default {
                Some(Expr::Str(d)) => format!("ByRef {name} As Const String = {}", basic_string(d)),
                _ => format!("ByRef {name} As Const String"),
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn fn_name(item: &Item) -> String {
    fn_name_of(&item.name)
}

/// [`fn_name`] of the item named `name`.
fn fn_name_of(name: &Ident) -> String {
    name.upper_camel()
}

fn item_fn(item: &Item) -> (bool, String) {
    let name = fn_name(item);
    if let Some(reason) = item_blocker(&FreeBasic, item) {
        return (
            false,
            format!("' {name}: not expressible with the FreeBASIC bindings: {reason}\n"),
        );
    }
    let st = lower_to_statements(&FreeBasic, &item.value);
    let mut out = String::new();
    for line in linear_comments(item, &st) {
        let _ = writeln!(out, "' {line}");
    }
    let _ = writeln!(out, "Function {name}({}) As Az{}", params_decl(item), item.ty);
    for (n, t) in &st.decls {
        match t.strip_prefix("ARRAY ") {
            Some(rest) => {
                let (last, ty) = rest.split_once(' ').unwrap_or((rest, ""));
                let _ = writeln!(out, "    Dim {n}(0 To {last}) As {ty}");
            }
            None => { let _ = writeln!(out, "    Dim {n} As {t}"); },
        }
    }
    for s in &st.body {
        let _ = writeln!(out, "    {s}");
    }
    let _ = write!(out, "    Return {}\nEnd Function\n", st.result);
    (true, out)
}

/// What the registration calls (only when a component takes parameters).
const REGISTRATION_HELPERS: &str = "
' The bytes of an AzString as a FreeBASIC string.
Function CssStrValue(ByRef s As Const AzString) As String
    Dim r As String = Space(CInt(s.vec.len))
    For j As Integer = 0 To CInt(s.vec.len) - 1
        r[j] = s.vec.ptr_[j]
    Next
    Return r
End Function

' The String value of the data-model field `fieldName`, or `fallback`.
Function ModelString(ByVal model As AzComponentDataModel Ptr, ByRef fieldName As Const String, ByRef fallback As Const String) As String
    For i As Integer = 0 To CInt(model->fields.len) - 1
        Dim f As AzComponentDataField Ptr = @(model->fields.ptr_[i])
        If CssStrValue(f->name) = fieldName AndAlso f->default_value.tag = AzOptionComponentDefaultValueTag_Some AndAlso f->default_value.Some.tag = AzComponentDefaultValueTag_String_ Then
            Return CssStrValue(f->default_value.Some.String_)
        End If
    Next
    Return fallback
End Function

' A String field of a component's data model.
Function StringField(ByRef fieldName As Const String, ByRef value As Const String, ByRef description As Const String) As AzComponentDataField
    Dim f As AzComponentDataField
    f.name = CssStr(fieldName)
    f.field_type = AzComponentFieldType_string()
    f.default_value = AzOptionComponentDefaultValue_some(AzComponentDefaultValue_string(CssStr(value)))
    f.required = 0
    f.description = CssStr(description)
    Return f
End Function
";

/// One component of the library: what is written for it, and the call that makes its
/// `ComponentDef`.
fn freebasic_component(
    s: &mut String,
    lib: &LibrarySpec,
    c: &ComponentSpec,
    item: &Item,
) -> String {
    let az = |s: &str| format!("CssStr({})", basic_string(s));
    let item_fn = fn_name(item);
    let cu = Ident::from_text(&c.name).upper_camel();
    let defaults: Vec<String> = item.params.iter().map(|p| basic_string(p.default_text())).collect();
    let _ = write!(
        s,
        "\n' `{}:{}` with its default arguments.\nFunction {item_fn}Default() As AzDom\n    \
         Return {item_fn}({})\nEnd Function\n",
        one_line(&lib.name),
        one_line(&c.name),
        defaults.join(", ")
    );
    let args: Vec<String> = item
        .params
        .iter()
        .map(|p| {
            format!(
                "ModelString(model, {}, {})",
                basic_string(&p.name.snake()),
                basic_string(p.default_text())
            )
        })
        .collect();
    let _ = write!(
        s,
        "\nFunction {cu}RenderFn Cdecl (ByVal def_ As AzComponentDef Ptr, ByVal model As \
         AzComponentDataModel Ptr, ByVal componentMap As AzComponentMap Ptr) As \
         AzResultStyledDomRenderDomError\n    Return \
         AzResultStyledDomRenderDomError_ok(AzStyledDom_createFromDom({item_fn}({})))\nEnd \
         Function\n",
        args.join(", ")
    );
    let _ = write!(s, "\nFunction {cu}Def() As AzComponentDef\n");
    if !item.params.is_empty() {
        let n = item.params.len();
        let _ = writeln!(s, "    Dim fields(0 To {}) As AzComponentDataField", n - 1);
        for (i, p) in item.params.iter().enumerate() {
            let desc = c.field_descriptions.get(i).map_or("", String::as_str);
            let _ = writeln!(
                s,
                "    fields({i}) = StringField({}, {}, {})",
                basic_string(&p.name.snake()),
                basic_string(p.default_text()),
                basic_string(desc)
            );
        }
    }
    let _ = write!(
        s,
        "    Dim d As AzComponentDef\n    d.id = AzComponentId_create({}, {})\n    \
         d.display_name = {}\n    d.description = {}\n    ' The CSS is applied per node by \
         {item_fn}.\n    d.css = {}\n    d.source = AzComponentSource_UserDefined\n    \
         d.data_model.name = {}\n    d.data_model.description = {}\n",
        az(&lib.name),
        az(&c.name),
        az(&c.display_name),
        az(&c.description),
        az(""),
        az(&c.data_model),
        az(&c.data_model_description),
    );
    if item.params.is_empty() {
        s.push_str("    d.data_model.fields = AzComponentDataFieldVec_create()\n");
    } else {
        let n = item.params.len();
        let _ = write!(
            s,
            "    d.data_model.fields = AzComponentDataFieldVec_copyFromPtr(@fields(0), {n})\n    \
             ' copyFromPtr cloned them.\n    For i As Integer = 0 To {}\n        \
             AzComponentDataField_delete(@fields(i))\n    Next\n",
            n - 1
        );
    }
    let _ = write!(
        s,
        "    d.render_fn = @{cu}RenderFn\n    d.codegen = {}\n    d.render_fn_source = \
         AzOptionString_none()\n    Return d\nEnd Function\n",
        FreeBasic
            .variant_expr("ComponentCodegen", "RenderFunction", &[])
            .unwrap_or_default()
    );
    format!("{cu}Def()")
}

/// Emits FreeBASIC component library registration (`m.library`), including
/// default-argument wrappers, `Cdecl` render callbacks, `ComponentDef` structs,
/// and `Add<Library>Library` (redeclaring `AzAppConfig_addComponentLibrary` with
/// the raw function pointer signature expected by libazul).
fn freebasic_registration(m: &Module, lib: &LibrarySpec) -> String {
    let lu = Ident::from_text(&lib.name).upper_camel();
    let az = |s: &str| format!("CssStr({})", basic_string(s));
    let components: Vec<(&ComponentSpec, &Item)> = lib
        .components
        .iter()
        .filter_map(|c| m.item(&c.item).map(|i| (c, i)))
        .collect();
    let mut s = String::from("\n' -- registration --\n");
    if components.iter().any(|(_, i)| !i.params.is_empty()) {
        s.push_str(REGISTRATION_HELPERS);
    }
    let mut defs: Vec<String> = Vec::new();
    for (c, item) in &components {
        defs.push(freebasic_component(&mut s, lib, c, item));
    }
    let _ = write!(
        s,
        "\n' The component library `{}` (the function libazul calls).\nFunction \
         Register{lu}Library Cdecl () As AzComponentLibrary\n",
        one_line(&lib.name)
    );
    if !defs.is_empty() {
        let _ = writeln!(s, "    Dim defs(0 To {}) As AzComponentDef", defs.len() - 1);
        for (i, d) in defs.iter().enumerate() {
            let _ = writeln!(s, "    defs({i}) = {d}");
        }
    }
    let _ = write!(
        s,
        "    Dim library As AzComponentLibrary\n    library.name = {}\n    library.version = \
         {}\n    library.description = {}\n",
        az(&lib.name),
        az(&lib.version),
        az("Exported from AzBuilder"),
    );
    if defs.is_empty() {
        s.push_str("    library.components = AzComponentDefVec_create()\n");
    } else {
        let _ = write!(
            s,
            "    library.components = AzComponentDefVec_copyFromPtr(@defs(0), {})\n    ' \
             copyFromPtr cloned them.\n    For i As Integer = 0 To {}\n        \
             AzComponentDef_delete(@defs(i))\n    Next\n",
            defs.len(),
            defs.len() - 1
        );
    }
    let _ = write!(
        s,
        "    library.exportable = 1\n    library.modifiable = 0\n    library.data_models = \
         AzComponentDataModelVec_create()\n    library.enum_models = \
         AzComponentEnumModelVec_create()\n    Return library\nEnd Function\n\n' \
         AzAppConfig_addComponentLibrary as libazul exports it: it takes the register \
         function.\nDeclare Sub AzAppConfigAddComponentLibraryFn Cdecl Alias \
         \"AzAppConfig_addComponentLibrary\" (ByVal appConfig As AzAppConfig Ptr, ByVal \
         libraryName As AzString, ByVal registerFn As AzRegisterComponentLibraryFnType)\n\n' \
         Registers the library `{}` on the app config at appConfig.\nSub Add{lu}Library(ByVal \
         appConfig As AzAppConfig Ptr)\n    AzAppConfigAddComponentLibraryFn(appConfig, {}, \
         @Register{lu}Library)\nEnd Sub\n",
        one_line(&lib.name),
        az(&lib.name),
    );
    s
}

/// Emits the FreeBASIC entry point for a DOM module (`m.app`), creating app data,
/// a `Cdecl` layout callback, and the window (avoiding `window`/`data` keywords
/// and redeclaring `AzWindowCreateOptions_create` with a function pointer).
fn freebasic_app_main(m: &Module) -> String {
    let Some(app) = &m.app else {
        return String::new();
    };
    let root = format!("{}()", app.root.upper_camel());
    let body = if app.is_body {
        root
    } else {
        format!("AzDom_withChild(AzDom_createBody(), {root})")
    };
    format!(
        "' {title} - generated by AzBuilder (azul-css codegen, FreeBASIC).\n' Copy \
         target/codegen/azul.bi and libazul here, then:\n'   fbc main.bas -p . -l azul && \
         ./main\n#include \"ui.bas\"\n\n' AzWindowCreateOptions_create as libazul exports it: it takes the \
         layout\n' function itself (azul.bi declares it with the AzLayoutCallback wrapper).\nDeclare \
         Function AzuiWindowCreateOptionsCreate Cdecl Alias \"AzWindowCreateOptions_create\" \
         (ByVal layoutCallback As AzLayoutCallbackType) As AzWindowCreateOptions\n\nType \
         AppData\n    unused As Long\nEnd Type\n\nSub \
         AppData_destructor Cdecl (ByVal p As Any Ptr)\nEnd Sub\n\nFunction Layout Cdecl (ByVal \
         appData As AzRefAny, ByVal info As AzLayoutCallbackInfo) As AzDom\n    Return \
         {body}\nEnd Function\n\nDim model As AppData\nDim modelWrapper As AzGlVoidPtrConst\nDim \
         windowOptions As AzWindowCreateOptions\nDim app As AzApp\n\nmodelWrapper.ptr_ = \
         @model\nmodelWrapper.run_destructor = 0\n\nwindowOptions = \
         AzuiWindowCreateOptionsCreate(@Layout)\nwindowOptions.window_state.title = \
         CssStr({title_str})\napp = AzApp_create(AzRefAny_newC(modelWrapper, SizeOf(AppData), \
         SizeOf(Long), 0, CssStr(\"AppData\"), @AppData_destructor, 0, 0), \
         AzAppConfig_create())\nAzApp_run(@app, windowOptions)\nAzApp_delete(@app)\n",
        title = one_line(&app.title),
        title_str = basic_string(&app.title),
    )
}

const CSS_STR: &str = "Function CssStr(ByRef s As Const String) As AzString
    Return AzString_copyFromBytes(CPtr(UByte Ptr, StrPtr(s)), 0, Len(s))
End Function
";

impl CodegenBackend for FreeBasic {
    fn lang(&self) -> &'static str {
        "freebasic"
    }

    fn aliases(&self) -> &'static [&'static str] {
        &["fb", "fbc"]
    }

    fn display_name(&self) -> &'static str {
        "FreeBASIC"
    }

    fn extension(&self) -> &'static str {
        "bas"
    }

    fn exports_dom(&self) -> bool {
        true
    }

    fn emit_module(&self, m: &Module) -> String {
        let mut out = String::from(
            "' Generated by azul-css codegen (FreeBASIC). Do not edit by hand.\n#include once \
             \"azul.bi\"\n",
        );
        if m.app.is_some()
            || m.library.is_some()
            || module_any(m, &|e| matches!(e, Expr::Str(_) | Expr::Param(_) | Expr::Concat(_)))
        {
            out.push('\n');
            out.push_str(CSS_STR);
        }
        for item in &m.items {
            out.push('\n');
            out.push_str(&item_fn(item).1);
        }
        if let Some(lib) = &m.library {
            out.push_str(&freebasic_registration(m, lib));
        }
        out
    }

    fn emit_project_files(&self, m: &Module) -> Vec<GeneratedFile> {
        if m.app.is_some() {
            return vec![
                GeneratedFile {
                    path: "ui.bas".to_string(),
                    contents: self.emit_module(m),
                },
                GeneratedFile {
                    path: "main.bas".to_string(),
                    contents: freebasic_app_main(m),
                },
            ];
        }
        let mut main = String::from(
            "' Copy target/codegen/azul.bi and libazul here, then:\n'   fbc main.bas -p . -l \
             azul && ./main\n#include \"styles.bas\"\n\n",
        );
        for item in m.items.iter().filter(|i| item_fn(i).0) {
            let name = fn_name(item);
            if item.ty == "Dom" {
                let _ = write!(
                    main,
                    "Dim {name}Value As AzDom = {name}()\nPrint \"{name}: built\"\n"
                );
                continue;
            }
            let _ = write!(
                main,
                "Dim {name}Value As Az{} = {name}()\nPrint \"{name}: \"; {name}Value.len; \" \
                 properties\"\n",
                item.ty
            );
        }
        vec![
            GeneratedFile {
                path: "styles.bas".to_string(),
                contents: self.emit_module(m),
            },
            GeneratedFile {
                path: "main.bas".to_string(),
                contents: main,
            },
        ]
    }
}
