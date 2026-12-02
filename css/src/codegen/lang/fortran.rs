//! Fortran (F2008 / gfortran) code generator targeting the `azul` module.
//!
//! Emits `azul_styles` and `azul_ui` using `target` arrays for `Vec` values and
//! `layout_callback_iface` app entry points. Unions are opaque (`opaque_(n)`), and
//! component registration is omitted (see [`REGISTRATION_BLOCKER`]).

use alloc::{
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};
use core::fmt::Write;

use super::linear::{item_blocker, linear_comments, lower_to_statements, LinearSyntax};
use crate::codegen::{
    ir::{snake_to_lower_camel, EnumShape, Expr, Ident, Item, Module, Prim},
    lang::{
        dom::{one_line, registration_note},
        variant_ctor_method, ConcatPart,
    },
    CodegenBackend, GeneratedFile,
};

/// Why the Fortran printer writes no component-library registration.
const REGISTRATION_BLOCKER: &str = "the Fortran bindings keep every tagged union as an opaque \
                                    blob, so its render function cannot read the String default \
                                    of a data-model field (an OptionComponentDefaultValue)";

/// The Fortran printer.
#[derive(Debug, Copy, Clone, Default)]
pub struct Fortran;

const MAX_IDENT_LEN: usize = 63;

/// `is_fortran_reserved` of `lang_fortran/mod.rs`.
static RESERVED: &[&str] = &[
    "if", "then", "else", "elseif", "endif", "do", "enddo", "end", "function", "subroutine",
    "module", "program", "type", "interface", "use", "implicit", "real", "integer", "logical",
    "character", "complex", "double", "precision", "kind", "len", "where", "elsewhere",
    "endwhere", "select", "case", "default", "endselect", "go", "goto", "continue", "stop",
    "return", "call", "pure", "elemental", "recursive", "result", "contains", "private",
    "public", "protected", "save", "data", "block", "common", "equivalence", "namelist",
    "external", "intrinsic", "optional", "parameter", "pointer", "target", "allocatable",
    "dimension", "intent", "in", "out", "inout", "value", "volatile", "asynchronous", "bind",
    "import", "abstract", "class", "deferred", "extends", "final", "generic", "non_overridable",
    "nopass", "pass", "procedure", "sequence", "abs", "min", "max", "size", "data_", "r",
];

/// `truncate_identifier` of `lang_fortran/mod.rs`.
fn truncate(name: &str) -> String {
    if name.len() <= MAX_IDENT_LEN {
        return name.to_string();
    }
    let head: String = name.chars().take(MAX_IDENT_LEN - 9).collect();
    let mut hash: u32 = 0x811c_9dc5;
    for b in name.bytes() {
        hash ^= u32::from(b);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    format!("{head}_{hash:08x}")
}

/// `sanitize_identifier` of `lang_fortran/mod.rs`.
fn sanitize(name: &str) -> String {
    let out = if RESERVED.contains(&name.to_lowercase().as_str()) {
        format!("{name}_")
    } else if name.starts_with('_') {
        format!("f{name}")
    } else {
        name.to_string()
    };
    truncate(&out)
}

/// `pascal_to_snake_case` of `lang_fortran/mod.rs`.
fn pascal_to_snake(s: &str) -> String {
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// `fortran_alias_for` of `lang_fortran/functions.rs`: the Fortran name of
/// C symbol `Az<Class>_<method>`.
fn alias(c_symbol: &str) -> String {
    let snake = pascal_to_snake(c_symbol);
    if snake.len() <= MAX_IDENT_LEN {
        return snake;
    }
    if let Some((class, method)) = c_symbol.split_once('_') {
        let class = class.to_ascii_lowercase();
        for candidate in [
            format!("{class}_{}", pascal_to_snake(method)),
            format!("{class}_{}", method.to_ascii_lowercase()),
            format!("{class}{}", method.to_ascii_lowercase()),
        ] {
            if candidate.len() <= MAX_IDENT_LEN {
                return candidate;
            }
        }
    }
    truncate(&snake)
}

fn apply(f: &str, args: &[String]) -> String {
    format!("{f}({})", args.join(", "))
}

/// A parameter's Fortran name (a reserved word, or `r`, gets a `_`).
fn f_param(name: &Ident) -> String {
    sanitize(&name.snake())
}

/// The module of a DOM export (`azul_ui`) or of styles (`azul_styles`).
fn module_name(m: &Module) -> &'static str {
    if m.is_dom() {
        "azul_ui"
    } else {
        "azul_styles"
    }
}

/// A Fortran character literal (quote doubled); other non-printable bytes
/// are concatenated as `achar(n)`.
fn fortran_string(s: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut run = String::new();
    for b in s.bytes() {
        if (0x20..0x7f).contains(&b) {
            if b == b'\'' {
                run.push_str("''");
            } else {
                run.push(char::from(b));
            }
        } else {
            if !run.is_empty() || parts.is_empty() {
                parts.push(format!("'{run}'"));
                run.clear();
            }
            parts.push(format!("achar({b})"));
        }
    }
    if !run.is_empty() || parts.is_empty() {
        parts.push(format!("'{run}'"));
    }
    parts.join(" // ")
}

impl LinearSyntax for Fortran {
    fn int(&self, value: i128, ty: Prim) -> String {
        // no unsigned kinds: u8/u16/u32/u64 wrap into the signed kind
        let (v, kind) = match ty {
            Prim::U8 => (if value > 127 { value - 256 } else { value }, "c_int8_t"),
            Prim::I8 => (value, "c_int8_t"),
            Prim::U16 => (if value > 32_767 { value - 65_536 } else { value }, "c_int16_t"),
            Prim::I16 => (value, "c_int16_t"),
            Prim::U32 => (
                if value > 2_147_483_647 {
                    value - 4_294_967_296
                } else {
                    value
                },
                "c_int32_t",
            ),
            Prim::I32 => (value, "c_int32_t"),
            Prim::U64 | Prim::I64 => (value, "c_int64_t"),
            Prim::Usize => (value, "c_size_t"),
            Prim::Isize => (value, "c_intptr_t"),
            Prim::F32 | Prim::F64 | Prim::Bool => (value, "c_int"),
        };
        format!("{v}_{kind}")
    }

    fn float(&self, text: &str, ty: Prim) -> String {
        format!("{text}_{}", if ty == Prim::F64 { "c_double" } else { "c_float" })
    }

    fn boolean(&self, b: bool) -> String {
        String::from(if b { ".true._c_bool" } else { ".false._c_bool" })
    }

    fn clike(&self, ty: &str, variant: &str) -> String {
        sanitize(&format!("{ty}_{variant}"))
    }

    fn type_name(&self, ty: &str) -> String {
        format!("type(Az{ty})")
    }

    fn array_type(&self, elem: &str, n: usize) -> String {
        format!("ARRAY {n} type(Az{elem})")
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
        _tag: usize,
        _payload: Option<&str>,
    ) -> Vec<String> {
        // unreachable: `limitation` rejects every hand-built union
        vec![format!("{target}%opaque_ = 0")]
    }

    fn set_field(&self, target: &str, _ty: &str, field: &str, value: &str) -> String {
        format!("{target}%{} = {value}", sanitize(field))
    }

    fn set_elem(&self, arr: &str, index: usize, value: &str) -> String {
        format!("{arr}({}) = {value}", index + 1)
    }

    fn vec_from_array(&self, target: &str, ty: &str, elem: &str, arr: &str, count: &str) -> Vec<String> {
        let e = self.vec_expr(ty, elem, arr, count).unwrap_or_default();
        vec![format!("{target} = {e}")]
    }

    fn vec_empty(&self, target: &str, ty: &str) -> Vec<String> {
        vec![format!("{target} = {}()", alias(&format!("Az{ty}_create")))]
    }

    fn string(&self, target: &str, s: &str) -> Vec<String> {
        vec![format!("{target} = azul_string({})", fortran_string(s))]
    }

    fn limitation(&self, e: &Expr) -> Option<String> {
        match e {
            Expr::Variant {
                ty,
                shape: EnumShape::Generic { .. } | EnumShape::TaggedShadowed,
                ..
            } => Some(format!(
                "`{ty}` is an ABI-opaque blob in the Fortran bindings (no constructor)"
            )),
            Expr::Float { text, .. } if text == "nan" || text.ends_with("inf") => {
                Some("NaN / infinity has no Fortran literal".to_string())
            }
            _ => None,
        }
    }

    fn call_expr(&self, class: &str, method: &str, args: &[String]) -> Option<String> {
        let f = alias(&format!("Az{class}_{}", snake_to_lower_camel(method)));
        Some(apply(&f, args))
    }

    fn variant_expr(&self, ty: &str, variant: &str, args: &[String]) -> Option<String> {
        let f = alias(&format!("Az{ty}_{}", variant_ctor_method(variant)));
        Some(apply(&f, args))
    }

    fn struct_expr(&self, ty: &str, fields: &[(String, String)]) -> Option<String> {
        let fields: Vec<String> = fields
            .iter()
            .map(|(k, v)| format!("{}={v}", sanitize(k)))
            .collect();
        Some(format!("Az{ty}({})", fields.join(", ")))
    }

    fn string_expr(&self, s: &str) -> Option<String> {
        Some(format!("azul_string({})", fortran_string(s)))
    }

    fn vec_expr(&self, ty: &str, _elem: &str, arr: &str, count: &str) -> Option<String> {
        let f = alias(&format!("Az{ty}_copyFromPtr"));
        Some(format!("{f}(c_loc({arr}(1)), {count})"))
    }

    fn vec_empty_expr(&self, ty: &str) -> Option<String> {
        Some(format!("{}()", alias(&format!("Az{ty}_create"))))
    }

    fn dom_limitation(&self) -> Option<&'static str> {
        None
    }

    fn param_expr(&self, name: &Ident) -> Option<String> {
        Some(format!("azul_string({})", f_param(name)))
    }

    /// `azul_string('by ' // author)`.
    fn concat_expr(&self, parts: &[ConcatPart<'_>]) -> Option<String> {
        Some(format!("azul_string({})", f_joined(parts)))
    }

    fn item_call_limitation(&self) -> Option<&'static str> {
        None
    }

    /// A Fortran character expression: a literal, a dummy passed on, or
    /// `'by ' // author`.
    fn native_string_arg(&self, parts: &[ConcatPart<'_>]) -> String {
        f_joined(parts)
    }

    /// `render_card('Hi', title)`: another function of the module.
    fn item_call_expr(&self, item: &Ident, _params: &[Ident], args: &[String]) -> Option<String> {
        Some(apply(&fn_name_of(item), args))
    }
}

/// A Fortran character expression joined from `parts` (`'by ' // author`).
fn f_joined(parts: &[ConcatPart<'_>]) -> String {
    if parts.is_empty() {
        return fortran_string("");
    }
    parts
        .iter()
        .map(|p| match p {
            ConcatPart::Lit(s) => fortran_string(s),
            ConcatPart::Param(i) => f_param(i),
        })
        .collect::<Vec<_>>()
        .join(" // ")
}

fn fn_name(item: &Item) -> String {
    fn_name_of(&item.name)
}

/// [`fn_name`] of the item named `name`.
fn fn_name_of(name: &Ident) -> String {
    sanitize(&name.snake())
}

/// Generates `main.f90` around a DOM module (`m.app`), using a `layout_callback_iface`
/// callback returning an owned `dom_t`.
fn fortran_app_main(m: &Module) -> String {
    let Some(app) = &m.app else {
        return String::new();
    };
    let root = sanitize(&app.root.snake());
    let value = if app.is_body {
        format!("{root}()")
    } else {
        format!("az_dom_with_child(az_dom_create_body(), {root}())")
    };
    let raw_use = if app.is_body {
        String::new()
    } else {
        ", az_dom_with_child, az_dom_create_body".to_string()
    };
    format!(
        "! {title} - generated by AzBuilder (azul-css codegen, Fortran).\n! Build the azul modules \
         first (target/codegen/fortran: make), then:\n!   gfortran -ffree-line-length-none ui.f90 \
         main.f90 azul*.o -L. -lazul -o main && ./main\nmodule app_layout\n  use azul, only: \
         dom_t, layout_callback_info_t{raw_use}\n  use azul_ui, only: {root}\n  implicit \
         none\n\n  type :: app_data_t\n    integer :: unused = 0\n  end type app_data_t\n\n\
         contains\n\n  function layout(model, info) result(r)\n    class(*), intent(inout) :: \
         model\n    type(layout_callback_info_t), intent(inout) :: info\n    type(dom_t) :: r\n    \
         r%raw = {value}\n    r%owned = .true.\n  end function layout\n\nend module \
         app_layout\n\nprogram main\n  use azul, only: app_t, app_create, app_config_create, \
         window_create_options_t, window_create_options_create, azul_string\n  use app_layout, \
         only: app_data_t, layout\n  implicit none\n\n  type(app_t) :: app\n  \
         type(window_create_options_t) :: window\n\n  window = \
         window_create_options_create(layout)\n  window%raw%window_state%title = \
         azul_string({title_str})\n  app = app_create(app_data_t(), app_config_create())\n  call \
         app%run(window)\nend program main\n",
        title = one_line(&app.title),
        title_str = fortran_string(&app.title),
    )
}

fn item_fn(item: &Item) -> (bool, String) {
    let name = fn_name(item);
    if let Some(reason) = item_blocker(&Fortran, item) {
        return (
            false,
            format!("  ! {name}: not expressible with the Fortran bindings: {reason}\n"),
        );
    }
    let st = lower_to_statements(&Fortran, &item.value);
    let mut out = String::new();
    for line in linear_comments(item, &st) {
        let _ = writeln!(out, "  ! {line}");
    }
    let params: Vec<String> = item.params.iter().map(|p| f_param(&p.name)).collect();
    let _ = writeln!(out, "  function {name}({}) result(r)", params.join(", "));
    for p in &item.params {
        let ty = if p.ty == "String" {
            "character(len=*)".to_string()
        } else {
            format!("type(Az{})", p.ty)
        };
        let _ = writeln!(out, "    {ty}, intent(in) :: {}", f_param(&p.name));
    }
    let _ = writeln!(out, "    type(Az{}) :: r", item.ty);
    for (n, t) in &st.decls {
        match t.strip_prefix("ARRAY ") {
            Some(rest) => {
                let (len, ty) = rest.split_once(' ').unwrap_or((rest, ""));
                let _ = writeln!(out, "    {ty}, target :: {n}({len})");
            }
            None => { let _ = writeln!(out, "    {t} :: {n}"); },
        }
    }
    for s in &st.body {
        let _ = writeln!(out, "    {s}");
    }
    let _ = write!(out, "    r = {}\n  end function {name}\n", st.result);
    (true, out)
}

impl CodegenBackend for Fortran {
    fn lang(&self) -> &'static str {
        "fortran"
    }

    fn aliases(&self) -> &'static [&'static str] {
        &["f90", "gfortran"]
    }

    fn display_name(&self) -> &'static str {
        "Fortran"
    }

    fn extension(&self) -> &'static str {
        "f90"
    }

    fn exports_dom(&self) -> bool {
        true
    }

    fn emit_module(&self, m: &Module) -> String {
        let fns: Vec<(bool, String, String)> = m
            .items
            .iter()
            .map(|i| {
                let (ok, body) = item_fn(i);
                (ok, fn_name(i), body)
            })
            .collect();
        let module = module_name(m);
        let mut out = format!(
            "! Generated by azul-css codegen (Fortran). Do not edit by hand.\n! Compile with \
             -ffree-line-length-none (like the azul modules).\nmodule {module}\n  use \
             azul\n  implicit none\n  private\n",
        );
        for (ok, name, _) in &fns {
            if *ok {
                let _ = writeln!(out, "  public :: {name}");
            }
        }
        if let Some(lib) = &m.library {
            out.push('\n');
            for line in registration_note(lib, REGISTRATION_BLOCKER) {
                let _ = writeln!(out, "  ! {line}");
            }
        }
        out.push_str("\ncontains\n");
        for (_, _, body) in &fns {
            out.push('\n');
            out.push_str(body);
        }
        let _ = write!(out, "\nend module {module}\n");
        out
    }

    fn emit_project_files(&self, m: &Module) -> Vec<GeneratedFile> {
        if m.app.is_some() {
            return vec![
                GeneratedFile {
                    path: "ui.f90".to_string(),
                    contents: self.emit_module(m),
                },
                GeneratedFile {
                    path: "main.f90".to_string(),
                    contents: fortran_app_main(m),
                },
            ];
        }
        let built: Vec<&Item> = m.items.iter().filter(|i| item_fn(i).0).collect();
        let mut main = String::from(
            "! Build the azul modules first (target/codegen/fortran: make), then:\n!   gfortran \
             -ffree-line-length-none styles.f90 main.f90 azul*.o -L. -lazul -o main && \
             ./main\nprogram main\n  use azul\n  use azul_styles\n  implicit none\n",
        );
        if m.is_dom() {
            main = main.replace("  use azul_styles\n", "  use azul_ui\n");
        }
        for item in &built {
            let _ = writeln!(
                main,
                "  type(Az{}) :: {}_value",
                item.ty,
                fn_name(item)
            );
        }
        main.push('\n');
        for item in &built {
            let name = fn_name(item);
            if item.ty == "Dom" {
                let _ = write!(main, "  {name}_value = {name}()\n  print '(A)', '{name}: built'\n");
                continue;
            }
            let _ = write!(
                main,
                "  {name}_value = {name}()\n  print '(A, I0, A)', '{name}: ', {name}_value%len_, \
                 ' properties'\n"
            );
        }
        main.push_str("end program main\n");
        vec![
            GeneratedFile {
                path: "styles.f90".to_string(),
                contents: self.emit_module(m),
            },
            GeneratedFile {
                path: "main.f90".to_string(),
                contents: main,
            },
        ]
    }
}
