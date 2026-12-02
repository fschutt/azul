//! Common Lisp (CFFI) code generator targeting the `azul` / `azul-internal` packages.
//!
//! Emits `defcfun` style builders, `azul-ui` DOM expressions, and app entry points.
//! Unions without tagged helpers cannot be constructed directly from Lisp, and component
//! registration is omitted (see [`REGISTRATION_BLOCKER`]).

use alloc::{
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};
use core::fmt::Write;

use crate::codegen::{
    doc::{render, Doc},
    ir::{snake_to_lower_camel, EnumShape, Expr, Ident, Item, Module, Prim},
    lang::{
        dom::{one_line, registration_note, unused_params},
        expr_doc, item_comments, item_doc, module_any, variant_ctor_method, ConcatPart,
        ExprSyntax, MethodLayout,
    },
    CodegenBackend, GeneratedFile,
};

/// The Common Lisp printer.
#[derive(Debug, Copy, Clone, Default)]
pub struct Lisp;

/// Why the Common Lisp printer writes no component-library registration.
const REGISTRATION_BLOCKER: &str = "the Lisp binding makes C callbacks only through libazul's \
                                    host invoker, which has no kind for the bare ComponentRenderFn, \
                                    and CFFI's defcallback cannot return the struct it returns by \
                                    value";

/// A Lisp string literal.
fn lisp_lit(s: &str) -> String {
    let mut lit = String::from("\"");
    for c in s.chars() {
        if c == '"' || c == '\\' {
            lit.push('\\');
        }
        lit.push(c);
    }
    lit.push('"');
    lit
}

/// A parameter's Lisp name (`text-2`; a reserved symbol gets `lisp-`).
fn lisp_param(name: &Ident) -> String {
    kebab(&name.snake())
}

/// The package of a DOM export (`azul-ui`) or of styles (`azul-styles`).
fn package_name(m: &Module) -> &'static str {
    if m.is_dom() {
        "azul-ui"
    } else {
        "azul-styles"
    }
}

/// `is_lisp_reserved` of `lang_lisp/mod.rs`.
static RESERVED: &[&str] = &[
    "block", "catch", "eval-when", "flet", "function", "go", "if", "labels", "let", "let*",
    "load-time-value", "locally", "macrolet", "multiple-value-call", "multiple-value-prog1",
    "progn", "progv", "quote", "return-from", "setq", "symbol-macrolet", "tagbody", "the",
    "throw", "unwind-protect", "t", "nil", "lambda",
];

/// `to_kebab_case` of `lang_lisp/mod.rs` (always `az-` prefixed).
fn kebab_az(name: &str) -> String {
    let body = name.strip_prefix("Az").unwrap_or(name);
    let mut out = String::from("az-");
    let mut prev_lower = false;
    let mut prev_digit = false;
    for c in body.chars() {
        if c == '_' {
            out.push('-');
            prev_lower = false;
            prev_digit = false;
        } else if c.is_uppercase() {
            if prev_lower || prev_digit {
                out.push('-');
            }
            out.push(c.to_ascii_lowercase());
            prev_lower = false;
            prev_digit = false;
        } else if c.is_ascii_digit() {
            out.push(c);
            prev_lower = false;
            prev_digit = true;
        } else {
            out.push(c);
            prev_lower = true;
            prev_digit = false;
        }
    }
    while out.contains("--") {
        out = out.replace("--", "-");
    }
    out
}

/// `ident_to_kebab` of `lang_lisp/mod.rs` (slot names, enum keywords).
fn kebab(name: &str) -> String {
    let mut out = String::new();
    let mut prev_lower = false;
    let mut prev_digit = false;
    for c in name.chars() {
        if c == '_' {
            if !out.is_empty() && !out.ends_with('-') {
                out.push('-');
            }
            prev_lower = false;
            prev_digit = false;
        } else if c.is_uppercase() {
            if (prev_lower || prev_digit) && !out.is_empty() && !out.ends_with('-') {
                out.push('-');
            }
            out.push(c.to_ascii_lowercase());
            prev_lower = false;
            prev_digit = false;
        } else {
            out.push(c);
            prev_lower = c.is_ascii_lowercase();
            prev_digit = c.is_ascii_digit();
        }
    }
    if RESERVED.contains(&out.as_str()) {
        format!("lisp-{out}")
    } else {
        out
    }
}

/// `raw_fn_name` of `lang_lisp/mod.rs`, qualified.
fn raw_fn(c_name: &str) -> String {
    format!("azul-internal::%{}", kebab_az(&c_name.replace('_', "-")))
}

/// `(f a b)`, one argument per line when `broken`.
fn form(f: &str, args: Vec<Doc>, broken: bool) -> Doc {
    if args.is_empty() {
        return Doc::text(format!("({f})"));
    }
    let open = if broken {
        format!("({f}")
    } else {
        format!("({f} ")
    };
    Doc::list(&open, args, " ", ")", false, broken, false)
}

impl ExprSyntax for Lisp {
    fn int(&self, value: i128, _ty: Prim) -> String {
        value.to_string()
    }

    fn float(&self, text: &str, ty: Prim) -> String {
        if ty == Prim::F64 {
            format!("{text}d0")
        } else {
            text.to_string()
        }
    }

    fn boolean(&self, b: bool) -> String {
        String::from(if b { "t" } else { "nil" })
    }

    fn string(&self, s: &str) -> Doc {
        form("css-str", vec![Doc::text(lisp_lit(s))], false)
    }

    fn call(&self, class: &str, method: &str, args: Vec<Doc>, broken: bool) -> Doc {
        form(&raw_fn(&format!("Az{class}_{}", snake_to_lower_camel(method))), args, broken)
    }

    fn variant(&self, ty: &str, shape: EnumShape, variant: &str, args: Vec<Doc>, broken: bool) -> Doc {
        match shape {
            EnumShape::CLike => Doc::text(format!(":{}", kebab(variant))),
            EnumShape::Tagged => form(
                &raw_fn(&format!("Az{ty}_{}", variant_ctor_method(variant))),
                args,
                broken,
            ),
            // unreachable: `limitation` rejects hand-built unions
            EnumShape::TaggedShadowed | EnumShape::Generic { .. } => {
                Doc::text(format!("(error \"cannot build {ty}::{variant}\")"))
            }
        }
    }

    fn strukt(&self, _ty: &str, fields: Vec<(String, Doc)>, broken: bool) -> Doc {
        let mut items = Vec::new();
        for (k, v) in fields {
            items.push(Doc::text(format!("'azul-internal::{}", kebab(&k))));
            items.push(v);
        }
        form("list", items, broken)
    }

    fn vec(&self, ty: &str, elem: &str, items: Vec<Doc>, broken: bool) -> Doc {
        if items.is_empty() {
            return form(&raw_fn(&format!("Az{ty}_create")), Vec::new(), false);
        }
        form(
            "css-vec",
            vec![
                Doc::text(format!("#'{}", raw_fn(&format!("Az{ty}_copyFromPtr")))),
                Doc::text(format!("'azul-internal::{}", kebab_az(elem))),
                form("list", items, broken),
            ],
            broken,
        )
    }

    fn unsupported(&self, what: &str) -> Doc {
        Doc::text(format!("(error \"not expressible: {}\")", what.replace(['"', '\\'], "'")))
    }

    fn limitation(&self, e: &Expr) -> Option<String> {
        match e {
            Expr::Variant {
                ty,
                shape: EnumShape::Generic { .. } | EnumShape::TaggedShadowed,
                ..
            } => Some(format!(
                "CFFI cannot build the union `{ty}` from Lisp data (no constructor function)"
            )),
            Expr::Float { text, .. } if text == "nan" || text.ends_with("inf") => {
                Some("NaN / infinity has no portable Common Lisp literal".to_string())
            }
            _ => None,
        }
    }

    fn dom_limitation(&self) -> Option<&'static str> {
        None
    }

    /// `(azul-internal::%az-dom-with-child recv child)`: the raw C function
    /// takes `self` first; a chain nests.
    fn method(&self, recv: Doc, class: &str, method: &str, args: Vec<Doc>, layout: MethodLayout) -> Doc {
        let mut all = vec![recv];
        all.extend(args);
        form(
            &raw_fn(&format!("Az{class}_{}", snake_to_lower_camel(method))),
            all,
            layout.node_tall,
        )
    }

    fn param(&self, name: &Ident) -> Doc {
        form("css-str", vec![Doc::text(lisp_param(name))], false)
    }

    /// `(css-str (concatenate 'string "by " author))`.
    fn concat(&self, parts: &[ConcatPart<'_>]) -> Doc {
        form("css-str", vec![concatenate(parts)], false)
    }

    fn item_call_limitation(&self) -> Option<&'static str> {
        None
    }

    /// `(render-card "Hi" title)`: another function of the package.
    fn item_call(&self, item: &Ident, _params: &[Ident], args: Vec<Doc>, broken: bool) -> Doc {
        form(&fn_name_of(item), args, broken)
    }

    /// A Lisp string: a literal, a parameter passed on, or
    /// `(concatenate 'string "by " author)`.
    fn native_string(&self, parts: &[ConcatPart<'_>]) -> Doc {
        match parts {
            [] => Doc::text(lisp_lit("")),
            [ConcatPart::Lit(s)] => Doc::text(lisp_lit(s)),
            [ConcatPart::Param(p)] => Doc::text(lisp_param(p)),
            _ => concatenate(parts),
        }
    }
}

/// `(concatenate 'string "by " author)`: a Lisp string joined from `parts`.
fn concatenate(parts: &[ConcatPart<'_>]) -> Doc {
    let mut args = vec![Doc::text("'string")];
    args.extend(parts.iter().map(|p| match p {
        ConcatPart::Lit(s) => Doc::text(lisp_lit(s)),
        ConcatPart::Param(i) => Doc::text(lisp_param(i)),
    }));
    form("concatenate", args, false)
}

/// ` (&optional (title "Hello") ..)`'s lambda list: `()` without parameters.
fn lambda_list(item: &Item) -> String {
    if item.params.is_empty() {
        return "()".to_string();
    }
    let params: Vec<String> = item
        .params
        .iter()
        .map(|p| {
            p.default.as_ref().map_or_else(
                || lisp_param(&p.name),
                |d| format!("({} {})", lisp_param(&p.name), lisp_default(d)),
            )
        })
        .collect();
    format!("(&optional {})", params.join(" "))
}

/// A parameter default: a String default is the Lisp string (converted
/// where the parameter is used), anything else its expression.
fn lisp_default(d: &Expr) -> String {
    match d {
        Expr::Str(s) => lisp_lit(s),
        _ => expr_doc(&Lisp, d).flat(),
    }
}

const HELPERS: &str = r#"(defun css-type (name)
  "The CFFI type of the api.json type NAME: its union, struct or enum."
  (or (find-if (lambda (spec) (ignore-errors (cffi:foreign-type-size spec)))
               (list (list :union name) (list :struct name)))
      name))

(defun css-vec (copy-fn elem items)
  "Copies ITEMS into a foreign array of ELEM; COPY-FN clones them into a Vec."
  (let ((type (css-type elem))
        (n (length items)))
    (cffi:with-foreign-object (arr type n)
      (loop for item in items
            for i from 0
            do (setf (cffi:mem-aref arr type i) item))
      (funcall copy-fn arr n))))
"#;

const CSS_STR: &str = r#"(defun css-str (s)
  "An AzString holding the UTF-8 bytes of S."
  (cffi:with-foreign-string ((buf len) s :null-terminated-p nil)
    (azul-internal::%az-string-copy-from-bytes buf 0 len)))
"#;

fn fn_name(item: &Item) -> String {
    fn_name_of(&item.name)
}

/// [`fn_name`] of the item named `name`.
fn fn_name_of(name: &Ident) -> String {
    name.kebab()
}

fn item_fn(item: &Item) -> (bool, String) {
    let mut out = String::new();
    for line in &item_comments(&Lisp, item) {
        let _ = writeln!(out, ";; {line}");
    }
    let name = fn_name(item);
    match item_doc(&Lisp, item) {
        Ok(doc) => {
            let unused: Vec<String> = unused_params(item).iter().map(|p| lisp_param(&p.name)).collect();
            let ignore = if unused.is_empty() {
                String::new()
            } else {
                format!("  (declare (ignore {}))\n", unused.join(" "))
            };
            let _ = write!(
                out,
                "(defun {name} {}\n{ignore}  {})\n",
                lambda_list(item),
                render(&doc, "  ", 1)
            );
            (true, out)
        }
        Err(reason) => {
            let _ = writeln!(
                out,
                ";; {name}: not expressible with the Common Lisp bindings: {reason}"
            );
            (false, out)
        }
    }
}

impl CodegenBackend for Lisp {
    fn lang(&self) -> &'static str {
        "lisp"
    }

    fn aliases(&self) -> &'static [&'static str] {
        &["common-lisp", "cl", "sbcl"]
    }

    fn display_name(&self) -> &'static str {
        "Common Lisp"
    }

    fn extension(&self) -> &'static str {
        "lisp"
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
        let package = package_name(m);
        let mut out = format!(
            ";;;; Generated by azul-css codegen (Common Lisp). Do not edit by hand.\n(defpackage \
             #:{package}\n  (:use #:cl)\n  (:export",
        );
        for (ok, name, _) in &fns {
            if *ok {
                let _ = write!(out, " #:{name}");
            }
        }
        let _ = write!(out, "))\n\n(in-package #:{package})\n");
        if module_any(m, &|e| matches!(e, Expr::Vec { .. })) {
            out.push('\n');
            out.push_str(HELPERS);
        }
        if m.app.is_some()
            || module_any(m, &|e| matches!(e, Expr::Str(_) | Expr::Param(_) | Expr::Concat(_)))
        {
            out.push('\n');
            out.push_str(CSS_STR);
        }
        for (_, _, body) in &fns {
            out.push('\n');
            out.push_str(body);
        }
        if let Some(lib) = &m.library {
            out.push('\n');
            for line in registration_note(lib, REGISTRATION_BLOCKER) {
                let _ = writeln!(out, ";; {line}");
            }
        }
        out
    }

    fn emit_project_files(&self, m: &Module) -> Vec<GeneratedFile> {
        if m.app.is_some() {
            return vec![
                GeneratedFile {
                    path: "azul-app.asd".to_string(),
                    contents: asd("azul-app", "An app generated by AzBuilder", "ui"),
                },
                GeneratedFile {
                    path: "ui.lisp".to_string(),
                    contents: self.emit_module(m),
                },
                GeneratedFile {
                    path: "main.lisp".to_string(),
                    contents: lisp_app_main(m),
                },
            ];
        }
        let mut main = String::from(
            ";;;; Put target/codegen/azul.asd + azul.lisp where ASDF finds them and libazul \
             on the\n;;;; loader path, then:\n;;;;   sbcl --eval '(asdf:load-system \
             :azul-styles)' --eval '(azul-styles::main)' --quit\n(in-package \
             #:azul-styles)\n\n(defun main ()",
        );
        for item in m.items.iter().filter(|i| item_fn(i).0) {
            let name = fn_name(item);
            let _ = write!(
                main,
                "\n  (format t \"{name}: ~a properties~%\" (getf ({name}) 'azul-internal::len))"
            );
        }
        main.push_str(")\n");
        vec![
            GeneratedFile {
                path: "azul-styles.asd".to_string(),
                contents: asd("azul-styles", "Styles generated by azul-css codegen", "styles"),
            },
            GeneratedFile {
                path: "styles.lisp".to_string(),
                contents: self.emit_module(m),
            },
            GeneratedFile {
                path: "main.lisp".to_string(),
                contents: main,
            },
        ]
    }
}

/// The ASDF system `name` of `module` + `main`.
fn asd(name: &str, description: &str, module: &str) -> String {
    format!(
        "(asdf:defsystem #:{name}\n  :description \"{description}\"\n  :depends-on (#:azul \
         #:cffi)\n  :serial t\n  :components ((:file \"{module}\") (:file \"main\")))\n"
    )
}

/// Generates `main.lisp` around a DOM module (`m.app`), returning the root item in a
/// CLOS `azul::dom` and passing window options as raw 8-byte words (CFFI union limitation).
// `{value}` is a placeholder of the main-file text, filled by `str::replace`: not a format string.
#[allow(clippy::literal_string_with_formatting_args)]
fn lisp_app_main(m: &Module) -> String {
    let Some(app) = &m.app else {
        return String::new();
    };
    let root = format!("({})", app.root.kebab());
    let value = if app.is_body {
        root
    } else {
        format!("(azul-internal::%az-dom-with-child (azul-internal::%az-dom-create-body) {root})")
    };
    LISP_APP_MAIN
        .replace("{title}", &one_line(&app.title))
        .replace("{value}", &value)
        .replace("{title_lit}", &lisp_lit(&app.title))
}

/// [`lisp_app_main`]'s text (`{title}`, `{value}`, `{title_lit}` are
/// replaced).
const LISP_APP_MAIN: &str = r#";;;; {title} - generated by AzBuilder (azul-css codegen, Common Lisp).
;;;; Put target/codegen/azul.asd + azul.lisp where ASDF finds them and libazul on the
;;;; loader path, then:
;;;;   sbcl --eval '(asdf:load-system :azul-app)' --eval '(azul-ui::main)' --quit
(in-package #:azul-ui)

(defun layout-cb (data-ptr info-ptr)
  "The layout callback: the root item as the CLOS dom the host invoker takes."
  (declare (ignore data-ptr info-ptr))
  (make-instance 'azul::dom :ptr {value}))

;; The window options and AzApp_run cross by value as raw words (as in
;; examples/lisp): CFFI's struct translation cannot rebuild their unions.
(eval-when (:compile-toplevel :load-toplevel :execute)
  (defmacro def-word-struct (name n)
    `(cffi:defcstruct ,name
       ,@(loop for i below n
               collect (list (intern (format nil "W~D" i) :azul-ui) :uint64)))))

(def-word-struct wco-words
  #.(/ (cffi:foreign-type-size '(:struct azul-internal::az-window-create-options)) 8))

(cffi:defcfun ("AzWindowCreateOptions_createDefault" %wco-default-words)
    (:struct wco-words))

(cffi:defcfun ("AzApp_run" %app-run-words) :void
  (app  :pointer)
  (root (:struct wco-words)))

(defun window-state-slot (wco-ptr slot)
  "The address of SLOT of the window state inside the window options at WCO-PTR."
  (cffi:inc-pointer wco-ptr
                    (+ (cffi:foreign-slot-offset '(:struct azul-internal::az-window-create-options)
                                                 'azul-internal::window-state)
                       (cffi:foreign-slot-offset '(:struct azul-internal::az-full-window-state)
                                                 slot))))

(defun main ()
  (assert (zerop (mod (cffi:foreign-type-size '(:struct azul-internal::az-window-create-options)) 8)))
  (let* ((data (azul:refany-create :app-data))
         (cfg (azul:make-app-config-create))
         (app (azul:make-app-create data (azul:app-config-ptr cfg)))
         (wco-ptr (cffi:foreign-alloc '(:struct wco-words))))
    (setf (cffi:mem-ref wco-ptr '(:struct wco-words)) (%wco-default-words))
    (setf (cffi:mem-ref (window-state-slot wco-ptr 'azul-internal::layout-callback)
                        '(:struct azul-internal::az-layout-callback))
          (azul:register-callback "LayoutCallback" #'layout-cb))
    (setf (cffi:mem-ref (window-state-slot wco-ptr 'azul-internal::title)
                        '(:struct azul-internal::az-string))
          (css-str {title_lit}))
    (let ((app-buf (cffi:foreign-alloc '(:struct azul-internal::az-app))))
      (setf (cffi:mem-ref app-buf '(:struct azul-internal::az-app)) (azul:app-ptr app))
      (%app-run-words app-buf (cffi:mem-ref wco-ptr '(:struct wco-words))))))
"#;
