//! OCaml ctypes codegen printer targeting the `Azul` package (`doc/src/codegen/v2/lang_ocaml`).
//!
//! CSS values emit raw `foreign` bindings (`az_struct`, `az_union`, `CArray`) so
//! nested values avoid mixing owned records with raw structs; hand-built
//! `CssProperty` unions with constructors are omitted due to payload alignment.
//! DOM and app code use the idiomatic `snake_case` wrapper modules with `Fun.flip`.

use alloc::{
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};
use core::fmt::Write;

use crate::codegen::{
    doc::{render, Doc},
    ir::{lower_first, snake_to_lower_camel, EnumShape, Expr, Ident, Item, Module, Prim},
    lang::{
        dom::{
            chained_infix, is_dom_item, one_line, optional_or_unit_limitation, registration_note,
            unused_params, wrapper_struct_limitation, WrapperDom, WrapperDomSyntax,
        },
        escape_quoted, item_comments, item_doc, simple_snake, unicode_braced, variant_ctor_method,
        ConcatPart, ExprSyntax, MethodLayout,
    },
    lower_types::union_tag,
    CodegenBackend, GeneratedFile,
};

/// The OCaml printer.
#[derive(Debug, Copy, Clone, Default)]
pub struct OCaml;

/// `(f a b)`; `(f ())` without arguments.
fn app(f: String, args: Vec<Doc>, broken: bool) -> Doc {
    if args.is_empty() {
        return Doc::text(format!("({f} ())"));
    }
    let mut items = vec![Doc::text(f)];
    items.extend(args);
    Doc::list("(", items, " ", ")", false, broken, false)
}

/// The ctypes type value of an api.json type: `az_color_u`.
fn ctype(ty: &str) -> String {
    simple_snake(&format!("Az{ty}"))
}

impl ExprSyntax for OCaml {
    fn int(&self, value: i128, ty: Prim) -> String {
        let neg = |s: String| if value < 0 { format!("({s})") } else { s };
        match ty {
            Prim::U8 => format!("(Unsigned.UInt8.of_int {value})"),
            Prim::U16 => format!("(Unsigned.UInt16.of_int {value})"),
            Prim::U32 => format!("(Unsigned.UInt32.of_int {value})"),
            Prim::U64 => format!("(Unsigned.UInt64.of_int {value})"),
            Prim::Usize => format!("(Unsigned.Size_t.of_int {value})"),
            Prim::I32 => neg(format!("{value}l")),
            Prim::I64 => neg(format!("{value}L")),
            Prim::Isize => format!("(Ctypes.Ptrdiff.of_int ({value}))"),
            Prim::I8 | Prim::I16 | Prim::F32 | Prim::F64 | Prim::Bool => neg(value.to_string()),
        }
    }

    fn float(&self, text: &str, _ty: Prim) -> String {
        match text {
            "nan" => "Float.nan".to_string(),
            "inf" => "Float.infinity".to_string(),
            "-inf" => "Float.neg_infinity".to_string(),
            t if t.starts_with('-') => format!("({t})"),
            t => t.to_string(),
        }
    }

    fn boolean(&self, b: bool) -> String {
        b.to_string()
    }

    fn string(&self, s: &str) -> Doc {
        Doc::text(format!(
            "(azul_az_string \"{}\")",
            escape_quoted(s, &[], &unicode_braced)
        ))
    }

    fn call(&self, class: &str, method: &str, args: Vec<Doc>, broken: bool) -> Doc {
        app(
            lower_first(&format!("Az{class}_{}", snake_to_lower_camel(method))),
            args,
            broken,
        )
    }

    fn variant(&self, ty: &str, shape: EnumShape, variant: &str, args: Vec<Doc>, broken: bool) -> Doc {
        match shape {
            EnumShape::CLike => Doc::text(format!("({ty}.to_int {ty}.{variant})")),
            EnumShape::Tagged => app(
                lower_first(&format!("Az{ty}_{}", variant_ctor_method(variant))),
                args,
                broken,
            ),
            EnumShape::Generic { arg, .. } => {
                let tag = union_tag(ty, variant).unwrap_or(0);
                let payload = args.into_iter().next().map_or_else(
                    || Doc::text("None"),
                    |p| {
                        app(
                            "Some".to_string(),
                            vec![app(format!("az_payload {}", ctype(arg)), vec![p], broken)],
                            broken,
                        )
                    },
                );
                app(
                    format!("az_union {} {tag}", ctype(ty)),
                    vec![payload],
                    broken,
                )
            }
            // rejected by `limitation`
            EnumShape::TaggedShadowed => Doc::text("(failwith \"not expressible\")"),
        }
    }

    fn strukt(&self, ty: &str, fields: Vec<(String, Doc)>, broken: bool) -> Doc {
        let t = ctype(ty);
        let setters = fields
            .into_iter()
            .map(|(k, v)| {
                Doc::cat(vec![
                    Doc::text(format!("(fun v -> Ctypes.setf v {t}_field_{k} ")),
                    v,
                    Doc::text(")"),
                ])
            })
            .collect();
        app(
            format!("az_struct {t}"),
            vec![Doc::list("[", setters, "; ", "]", true, broken, false)],
            broken,
        )
    }

    fn vec(&self, ty: &str, elem: &str, items: Vec<Doc>, broken: bool) -> Doc {
        let f = lower_first(&format!("Az{ty}_copyFromPtr"));
        if items.is_empty() {
            return Doc::text(format!("({} ())", lower_first(&format!("Az{ty}_create"))));
        }
        let n = items.len();
        Doc::cat(vec![
            Doc::text(format!(
                "({f} (Ctypes.CArray.start (Ctypes.CArray.of_list {} ",
                ctype(elem)
            )),
            Doc::list("[", items, "; ", "]", false, broken, false),
            Doc::text(format!(")) (Unsigned.Size_t.of_int {n}))")),
        ])
    }

    fn unsupported(&self, _what: &str) -> Doc {
        Doc::text("(failwith \"not expressible\")")
    }

    fn limitation(&self, e: &Expr) -> Option<String> {
        match e {
            Expr::Variant {
                ty,
                shape: EnumShape::TaggedShadowed,
                variant,
                ..
            } => Some(format!(
                "{ty}.{variant} over its value alias: the OCaml bindings expose only the api.json \
                 constructor"
            )),
            _ => None,
        }
    }
}

const HELPERS: &str = r"(* A ctypes structure filled by setters. *)
let az_struct ty setters =
  let v = Ctypes.make ty in
  List.iter (fun set -> set v) setters;
  v

(* A CssPropertyValue alias (an opaque blob in the bindings): the u8 tag,
   then the payload at its own alignment. *)
let az_union ty tag payload =
  let v = Ctypes.make ty in
  let p = Ctypes.to_voidp (Ctypes.addr v) in
  Ctypes.(from_voidp uint8_t p <-@ Unsigned.UInt8.of_int tag);
  (match payload with None -> () | Some write -> write p);
  v

let az_payload t x p =
  Ctypes.(from_voidp t (to_voidp (from_voidp char p +@ alignment t)) <-@ x)
";

fn item_fn(item: &Item) -> String {
    let mut out = String::new();
    for line in &item_comments(&OCaml, item) {
        let _ = writeln!(out, "(* {} *)", line.replace("*)", "* )"));
    }
    let name = item.name.snake();
    match item_doc(&OCaml, item) {
        Ok(doc) => { let _ = write!(
            out,
            "let {name} () =\n  {}\n",
            render(&doc, "  ", 1)
        ); },
        Err(reason) => { let _ = writeln!(
            out,
            "(* not expressible with the OCaml bindings: {} *)",
            reason.replace("*)", "* )")
        ); },
    }
    out
}

// ── DOM export ──

/// OCaml keywords (`is_ocaml_reserved` in `lang_ocaml/mod.rs`): the
/// bindings give a function spelled like one a `_`; so does a parameter.
static KEYWORDS: &[&str] = &[
    "and", "as", "assert", "asr", "begin", "class", "constraint", "do", "done", "downto", "else",
    "end", "exception", "external", "false", "for", "fun", "function", "functor", "if", "in",
    "include", "inherit", "initializer", "land", "lazy", "let", "lor", "lsl", "lsr", "lxor",
    "match", "method", "mod", "module", "mutable", "new", "nonrec", "object", "of", "open", "or",
    "private", "rec", "sig", "struct", "then", "to", "true", "try", "type", "val", "virtual",
    "when", "while", "with", "effect",
];

/// `name`, or `name_` for a keyword.
fn ml_ident(name: String) -> String {
    if KEYWORDS.contains(&name.as_str()) {
        format!("{name}_")
    } else {
        name
    }
}

/// A parameter's OCaml name (also its label).
fn ml_param(name: &Ident) -> String {
    ml_ident(name.snake())
}

/// An OCaml string literal.
fn ml_str(s: &str) -> String {
    format!("\"{}\"", escape_quoted(s, &[], &unicode_braced))
}

/// `s` inside a `(* .. *)` comment: OCaml nests comments and lexes string
/// literals inside them, so neither a comment delimiter nor a `"` may stay.
fn ml_comment(s: &str) -> String {
    s.replace("(*", "( *").replace("*)", "* )").replace('"', "'")
}

/// A function argument: a literal, a parameter or a joined text stays as it
/// is (already atomic or parenthesized), an application gets parentheses.
fn ml_arg(d: Doc) -> Doc {
    match d {
        Doc::Text(_) => d,
        other => Doc::cat(vec![Doc::text("("), other, Doc::text(")")]),
    }
}

/// `f a b` (`f ()` without arguments), every argument atomic.
fn ml_apply(f: String, args: Vec<Doc>) -> Doc {
    if args.is_empty() {
        return Doc::cat(vec![Doc::text(format!("{f} ()"))]);
    }
    let mut parts = vec![Doc::text(f)];
    for a in args {
        parts.push(Doc::text(" "));
        parts.push(ml_arg(a));
    }
    Doc::cat(parts)
}

/// The DOM through the idiomatic modules (`Dom`, `SmallAriaInfo`).
#[derive(Debug, Copy, Clone, Default)]
struct OCamlDom;

impl WrapperDomSyntax for OCamlDom {
    fn base(&self) -> &dyn ExprSyntax {
        &OCaml
    }

    fn native_string(&self, s: &str) -> Doc {
        Doc::text(ml_str(s))
    }

    /// `Button.create_raw label`: the class module's `create` is a smart constructor that
    /// already returns the `dom`, so a builder chain starts at `create_raw`.
    fn factory(&self, class: &str, method: &str, args: Vec<Doc>, _broken: bool) -> Doc {
        let method = if method == "create" { "create_raw" } else { method };
        ml_apply(format!("{class}.{}", ml_ident(method.to_string())), args)
    }

    /// A constructor of the class's variant type (`ButtonType.Primary`), or an `option`.
    fn variant(&self, ty: &str, shape: EnumShape, variant: &str, args: Vec<Doc>, _broken: bool) -> Doc {
        match (shape, variant) {
            (EnumShape::CLike, _) => Doc::text(format!("{ty}.{variant}")),
            (_, "Some") => {
                let mut parts = vec![Doc::text("Some ")];
                parts.extend(args.into_iter().map(ml_arg));
                Doc::cat(parts)
            }
            _ => Doc::text("None"),
        }
    }

    /// `StringVec.of_list ["a"; "b"]`, the constructor every Vec module has.
    fn list(&self, ty: &str, _elem: &str, items: Vec<Doc>, broken: bool) -> Doc {
        if items.is_empty() {
            // a `Cat`, so that an argument position puts it in parentheses
            return Doc::cat(vec![Doc::text(format!("{ty}.create ()"))]);
        }
        Doc::cat(vec![
            Doc::text(format!("{ty}.of_list ")),
            Doc::list("[", items.into_iter().map(ml_arg).collect(), "; ", "]", false, broken, false),
        ])
    }

    fn limitation(&self, e: &Expr) -> Option<String> {
        optional_or_unit_limitation(e).or_else(|| wrapper_struct_limitation(e))
    }

    /// Passes the receiver as the first argument, so pipelines flip
    /// single-argument builder methods.
    fn method(&self, recv: Doc, class: &str, method: &str, args: Vec<Doc>, _layout: MethodLayout) -> Doc {
        let f = format!("{class}.{}", ml_ident(method.to_string()));
        let link = match args.len() {
            0 => Doc::text(format!("|> {f}")),
            1 => Doc::cat(vec![
                Doc::text(format!("|> Fun.flip {f} ")),
                ml_arg(args.into_iter().next().unwrap_or_else(|| Doc::text("()"))),
            ]),
            _ => {
                let mut parts = vec![Doc::text(format!("|> (fun dom' -> {f} dom'"))];
                for a in args {
                    parts.push(Doc::text(" "));
                    parts.push(ml_arg(a));
                }
                parts.push(Doc::text(")"));
                Doc::cat(parts)
            }
        };
        chained_infix(recv, link)
    }

    fn param(&self, name: &Ident) -> Doc {
        Doc::text(ml_param(name))
    }

    fn concat(&self, parts: &[ConcatPart<'_>]) -> Doc {
        let joined = parts
            .iter()
            .map(|p| match p {
                ConcatPart::Lit(s) => ml_str(s),
                ConcatPart::Param(i) => ml_param(i),
            })
            .collect::<Vec<_>>()
            .join(" ^ ");
        Doc::text(format!("({joined})"))
    }

    fn item_call_limitation(&self) -> Option<&'static str> {
        None
    }

    /// Calls a previously defined DOM item function with labeled arguments and
    /// trailing `()` (parenthesized by `ml_arg` when passed as an argument).
    fn item_call(&self, item: &Ident, params: &[Ident], args: Vec<Doc>, _broken: bool) -> Doc {
        let mut parts = vec![Doc::text(ml_ident(item.snake()))];
        for (p, a) in params.iter().zip(args) {
            parts.push(Doc::text(format!(" ~{}:", ml_param(p))));
            parts.push(ml_arg(a));
        }
        parts.push(Doc::text(" ()"));
        Doc::cat(parts)
    }
}

/// A DOM item: a function of optional labeled strings (defaulting to the
/// values the item was made with) and `()`.
fn dom_item_fn(item: &Item) -> String {
    let syntax = WrapperDom(OCamlDom);
    let mut out = String::new();
    for line in &item_comments(&syntax, item) {
        let _ = writeln!(out, "(* {} *)", ml_comment(line));
    }
    let mut params: Vec<String> = item
        .params
        .iter()
        .map(|p| match &p.default {
            Some(Expr::Str(d)) => format!("?({} = {})", ml_param(&p.name), ml_str(d)),
            _ => format!("~({} : string)", ml_param(&p.name)),
        })
        .collect();
    params.push("()".to_string());
    let head = format!(
        "let {} {} : {}.t =",
        ml_ident(item.name.snake()),
        params.join(" "),
        item.ty
    );
    match item_doc(&syntax, item) {
        Ok(doc) => {
            // dune's dev profile makes an unused variable an error.
            let unused: String = unused_params(item).iter().fold(String::new(), |mut acc, p| {
                let _ = writeln!(acc, "  let _ = {} in", ml_param(&p.name));
                acc
            });
            let _ = write!(out, "{head}\n{unused}  {}\n", render(&doc, "  ", 1));
        }
        Err(reason) => {
            let unused: String = item.params.iter().fold(String::new(), |mut acc, p| {
                let _ = writeln!(acc, "  let _ = {} in", ml_param(&p.name));
                acc
            });
            let _ = write!(
                out,
                "(* not expressible with the OCaml bindings: {} *)\n{head}\n{unused}  failwith {}\n",
                ml_comment(&reason),
                ml_str(&format!("not expressible: {reason}"))
            );
        }
    }
    out
}

/// Why the OCaml bindings cannot register a component library.
const NO_REGISTRATION: &str = "the OCaml bindings cannot fill one: ComponentDef and \
                               ComponentLibrary have no constructor in the idiomatic modules, \
                               and ComponentRenderFn is a \
                               bare `unit ptr` without the host-handle route that \
                               RegisterComponentLibraryFn has, so a render_fn would be a \
                               hand-made ctypes-foreign closure writing a \
                               ResultStyledDomRenderDomError, which the bindings model only as \
                               an opaque blob";

/// The app's `main.ml` around a DOM module (`m.app`) in `ui.ml`. The
/// idiomatic `WindowCreateOptions` sets no window title (it is a field of
/// the raw `window_state`).
fn app_main(m: &Module) -> String {
    let Some(app) = &m.app else {
        return String::new();
    };
    let root = format!("Ui.{} ()", ml_ident(app.root.snake()));
    let body = if app.is_body {
        root
    } else {
        format!("Azul.Dom.with_child (Azul.Dom.create_body ()) ({root})")
    };
    format!(
        "(* {} - generated by AzBuilder (azul-css codegen, OCaml). *)\n\n(* The app's data: the \
         layout callback gets it back. *)\ntype app_data = App_data\n\nlet model : app_data \
         Azul.RefAny.key = Azul.RefAny.key \"app_data\"\n\nlet layout (_ : app_data) (_info : \
         Azul.LayoutCallbackInfo.t) : Azul.Dom.t =\n  {body}\n\nlet () =\n  let data = \
         Azul.RefAny.upcast model App_data in\n  let window = Azul.WindowCreateOptions.create \
         ~layout:(Azul.RefAny.lift model layout) () in\n  let app_config = Azul.AppConfig.create \
         () in\n  let app = Azul.App.create ~data ~app_config () in\n  Azul.App.run app window\n",
        ml_comment(&one_line(&app.title))
    )
}

/// The `dune` file of an executable `main` over `main.ml` and `<module>.ml`;
/// `azul` names the copy of the bindings.
fn dune(module: &str, azul: &str) -> String {
    format!(
        "; Copy target/codegen/ocaml/ (library `azul`) to {azul} and libazul here,\n; then: dune \
         exec ./main.exe\n(executable\n (name main)\n (modules main {module})\n (libraries ctypes \
         ctypes-foreign azul))\n"
    )
}

impl CodegenBackend for OCaml {
    fn lang(&self) -> &'static str {
        "ocaml"
    }

    fn aliases(&self) -> &'static [&'static str] {
        &["ml"]
    }

    fn display_name(&self) -> &'static str {
        "OCaml"
    }

    fn extension(&self) -> &'static str {
        "ml"
    }

    fn exports_dom(&self) -> bool {
        true
    }

    fn emit_module(&self, m: &Module) -> String {
        let mut out =
            String::from("(* Generated by azul-css codegen (OCaml). Do not edit by hand. *)\nopen Azul\n");
        // The raw-layer helpers serve CSS values only.
        if !m.is_dom() || m.items.iter().any(|i| !is_dom_item(i)) {
            out.push('\n');
            out.push_str(HELPERS);
        }
        for item in &m.items {
            out.push('\n');
            if is_dom_item(item) {
                out.push_str(&dom_item_fn(item));
            } else {
                out.push_str(&item_fn(item));
            }
        }
        if let Some(lib) = &m.library {
            out.push('\n');
            for line in registration_note(lib, NO_REGISTRATION) {
                let _ = writeln!(out, "(* {} *)", ml_comment(&line));
            }
        }
        out
    }

    fn emit_project_files(&self, m: &Module) -> Vec<GeneratedFile> {
        if m.app.is_some() {
            return vec![
                GeneratedFile {
                    path: "dune-project".to_string(),
                    contents: "(lang dune 3.0)\n".to_string(),
                },
                GeneratedFile {
                    path: "dune".to_string(),
                    // A copy that keeps its own dune-project is a project of
                    // its own, whose private library `azul` is out of reach.
                    contents: dune("ui", "./azul (without its dune-project)"),
                },
                GeneratedFile {
                    path: "ui.ml".to_string(),
                    contents: self.emit_module(m),
                },
                GeneratedFile {
                    path: "main.ml".to_string(),
                    contents: app_main(m),
                },
            ];
        }
        let mut main = String::from("let () =\n");
        for (i, item) in m.items.iter().enumerate() {
            let name = item.name.snake();
            let sep = if i + 1 < m.items.len() { ";" } else { "" };
            let _ = write!(
                main,
                "  ignore (Styles.{name} ());\n  print_endline \"{name}: built\"{sep}\n"
            );
        }
        if m.items.is_empty() {
            main.push_str("  ()\n");
        }
        vec![
            GeneratedFile {
                path: "dune-project".to_string(),
                contents: "(lang dune 3.0)\n".to_string(),
            },
            GeneratedFile {
                path: "dune".to_string(),
                contents: dune("styles", "./azul"),
            },
            GeneratedFile {
                path: "styles.ml".to_string(),
                contents: self.emit_module(m),
            },
            GeneratedFile {
                path: "main.ml".to_string(),
                contents: main,
            },
        ]
    }
}
