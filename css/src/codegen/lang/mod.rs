//! Per-language codegen printers implementing [`ExprSyntax`] and
//! [`CodegenBackend`](super::CodegenBackend), walked uniformly via [`expr_doc`].

use alloc::{
    boxed::Box,
    format,
    string::{String, ToString},
    vec::Vec,
};
use core::fmt::Write;

pub use super::ir::is_droppable_vec;
use super::{
    doc::Doc,
    ir::{EnumShape, Expr, Ident, Module, Prim},
    CodegenBackend,
};

pub mod ada;
pub mod algol68;
pub mod c;
pub mod cobol;
pub mod cpp;
pub mod crystal;
pub mod csharp;
pub mod d;
pub mod dom;
pub mod fortran;
pub mod freebasic;
pub mod go;
pub mod haskell;
pub mod java;
pub mod julia;
pub mod kotlin;
pub mod linear;
pub mod lisp;
pub mod lua;
pub mod nim;
pub mod node;
pub mod ocaml;
pub mod odin;
pub mod pascal;
pub mod perl;
pub mod php;
pub mod powershell;
pub mod python;
pub mod racket;
pub mod red;
pub mod ruby;
pub mod rust;
pub mod scala;
pub mod smalltalk;
pub mod swift;
pub mod v;
pub mod vb6;
pub mod zig;

/// How one language spells the IR node kinds.
pub trait ExprSyntax {
    /// An integer literal of type `ty`.
    fn int(&self, value: i128, ty: Prim) -> String;
    /// A float literal; `text` is canonical (`"10.0"`, `"-0.5"`, `"nan"`,
    /// `"inf"`, `"-inf"`).
    fn float(&self, text: &str, ty: Prim) -> String;
    fn boolean(&self, b: bool) -> String;
    /// An api.json `String` built from `s`.
    fn string(&self, s: &str) -> Doc;
    /// `class::method(args)` (api.json `snake_case` method name).
    fn call(&self, class: &str, method: &str, args: Vec<Doc>, broken: bool) -> Doc;
    /// An enum variant (`args` empty for a unit variant).
    fn variant(&self, ty: &str, shape: EnumShape, variant: &str, args: Vec<Doc>, broken: bool) -> Doc;
    /// A struct literal, fields in declaration order.
    fn strukt(&self, ty: &str, fields: Vec<(String, Doc)>, broken: bool) -> Doc;
    /// An `XxxVec` from its items (already filtered of unsupported ones).
    fn vec(&self, ty: &str, elem: &str, items: Vec<Doc>, broken: bool) -> Doc;
    /// A value the bindings cannot express (only reached outside a Vec).
    fn unsupported(&self, what: &str) -> Doc;

    /// A text item of a list (`StringVec`): the language's own string, where
    /// [`Self::string`] makes the binding's string class (`azul.Str(..)`).
    fn list_string(&self, s: &str) -> Doc {
        self.string(s)
    }

    /// Why this language's bindings cannot build the node `e` itself (not its
    /// children), e.g. "the Python bindings cannot build a Vec of 2+ items".
    /// The nearest droppable list (see [`is_droppable_vec`]) then drops the
    /// item containing it. Default: no limitation.
    fn limitation(&self, _e: &Expr) -> Option<String> {
        None
    }

    /// The value of struct field `field` as the struct literal takes it,
    /// given its ordinary layout `value` (Crystal fills a lib struct with
    /// raw C values). Default: `value` unchanged.
    fn field_value(&self, _field: &Expr, value: Doc) -> Doc {
        value
    }

    // ── DOM construction (Expr::Method / Param / Concat) ──

    /// Why this language does not print the DOM node kinds ([`Expr::Method`],
    /// [`Expr::Param`], [`Expr::Concat`]) and item parameters, or `None` once
    /// its printer implements [`Self::method`], [`Self::param`],
    /// [`Self::concat`] and prints `Item::params`. Default: not implemented.
    fn dom_limitation(&self) -> Option<&'static str> {
        Some(
            "DOM export (builder methods and parameters) is not implemented for this language's \
             printer yet",
        )
    }

    /// `recv.method(args)`: the by-value `self` method `class.method`.
    /// `layout.node_tall`: the whole node is tall (a chain of 2+ methods,
    /// or a tall part); `layout.args_tall`: one of `args` is tall.
    fn method(
        &self,
        _recv: Doc,
        class: &str,
        method: &str,
        _args: Vec<Doc>,
        _layout: MethodLayout,
    ) -> Doc {
        self.unsupported(&format!("{class}.{method}"))
    }

    /// Item parameter `name` (a native string of the language), as the
    /// api.json `String` a call takes.
    fn param(&self, name: &Ident) -> Doc {
        self.unsupported(&format!("parameter {}", name.snake()))
    }

    /// An api.json `String` joined from `parts`.
    fn concat(&self, _parts: &[ConcatPart<'_>]) -> Doc {
        self.unsupported("a string joined from parameters")
    }

    // ── component boundaries (Expr::ItemCall) ──

    /// Why this language does not print a call of another item of the
    /// module ([`Expr::ItemCall`], a component's render function), or
    /// `None` once its printer implements [`Self::item_call`] (and, where
    /// its native string is not its api.json `String`,
    /// [`Self::native_string`]). Default: not implemented.
    fn item_call_limitation(&self) -> Option<&'static str> {
        Some(ITEM_CALL_LIMITATION)
    }

    /// `item(args)`: a call of the module's item `item` (spelled the way
    /// the printer names its items); `args` are native strings, `params`
    /// the callee's parameter names (one per argument, for the languages
    /// that pass by label / keyword).
    fn item_call(&self, item: &Ident, _params: &[Ident], _args: Vec<Doc>, _broken: bool) -> Doc {
        self.unsupported(&format!("a call of {}", item.snake()))
    }

    /// A `String` argument of an item call, from `parts`: the language's
    /// native string accepted by the callee's parameter. Defaults to the
    /// api.json `String` spelling ([`Self::string`] / [`Self::param`] /
    /// [`Self::concat`]) when the binding's `String` matches its native string.
    fn native_string(&self, parts: &[ConcatPart<'_>]) -> Doc {
        match parts {
            [] => self.string(""),
            [ConcatPart::Lit(s)] => self.string(s),
            [ConcatPart::Param(p)] => self.param(p),
            _ => self.concat(parts),
        }
    }
}

// ------------------------------------------------------------------ markers

/// The words of the line that opens the widget part of a program. The page crops between the
/// two markers, a person copies what is between them, the check compiles the whole program.
pub const WIDGET_BEGIN: &str = "azul-widget:begin";
/// The words of the line that closes the widget part of a program.
pub const WIDGET_END: &str = "azul-widget:end";

/// How a language writes a comment that fills a line.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum CommentStyle {
    /// `// text` (Rust, C-family, C#, Java, Kotlin, Scala, Go, Swift, Zig, D, Node, PHP, Odin, V).
    Slashes,
    /// `# text` (Python, Ruby, Perl, Julia, Crystal, Nim, PowerShell, Red).
    Hash,
    /// `-- text` (Lua, Haskell, Ada, ...).
    Dashes,
    /// `/* text */` (C, C++ where a line comment is not wanted).
    CBlock,
    /// `(* text *)` (OCaml).
    ParenStar,
    /// `{ text }` (Pascal).
    Braces,
    /// `; text` (Lisp, Racket).
    Semicolon,
    /// `! text` (Fortran).
    Bang,
    /// `' text` (FreeBASIC, VB).
    Apostrophe,
    /// `"text"` (Smalltalk).
    Quotes,
    /// `*> text` (free-form COBOL).
    StarGreater,
}

/// `text` as a comment line of `style`, without a line break.
#[must_use]
pub fn comment_line(style: CommentStyle, text: &str) -> String {
    match style {
        CommentStyle::Slashes => format!("// {text}"),
        CommentStyle::Hash => format!("# {text}"),
        CommentStyle::Dashes => format!("-- {text}"),
        CommentStyle::CBlock => format!("/* {text} */"),
        CommentStyle::ParenStar => format!("(* {text} *)"),
        CommentStyle::Braces => format!("{{ {text} }}"),
        CommentStyle::Semicolon => format!("; {text}"),
        CommentStyle::Bang => format!("! {text}"),
        CommentStyle::Apostrophe => format!("' {text}"),
        CommentStyle::Quotes => format!("\"{text}\""),
        CommentStyle::StarGreater => format!("*> {text}"),
    }
}

/// The comment style of the language with id `lang` (see [`CodegenBackend::lang`]).
#[must_use]
pub fn comment_style_of(lang: &str) -> CommentStyle {
    match lang {
        "python" | "ruby" | "perl" | "julia" | "crystal" | "nim" | "powershell" | "algol68" => {
            CommentStyle::Hash
        }
        "lua" | "haskell" | "ada" => CommentStyle::Dashes,
        "ocaml" => CommentStyle::ParenStar,
        "pascal" => CommentStyle::Braces,
        "lisp" | "racket" | "red" => CommentStyle::Semicolon,
        "fortran" => CommentStyle::Bang,
        "freebasic" | "vb6" => CommentStyle::Apostrophe,
        "smalltalk" => CommentStyle::Quotes,
        "cobol" => CommentStyle::StarGreater,
        _ => CommentStyle::Slashes,
    }
}

/// `full` with the widget part marked between the begin and the end marker.
///
/// The widget part is the lines of `full` that its `frame` (the same program without any item) does
/// not have. Without such lines (a frame that is not a prefix and a suffix of the program) `full`
/// comes back unmarked.
#[must_use]
pub fn mark_widget(style: CommentStyle, full: &str, frame: &str) -> String {
    let full_lines: Vec<&str> = full.lines().collect();
    let frame_lines: Vec<&str> = frame.lines().collect();
    let prefix = full_lines
        .iter()
        .zip(&frame_lines)
        .take_while(|(a, b)| a == b)
        .count();
    let suffix = full_lines
        .iter()
        .rev()
        .zip(frame_lines.iter().rev())
        .take(frame_lines.len().saturating_sub(prefix))
        .take_while(|(a, b)| a == b)
        .count();
    let end = full_lines.len().saturating_sub(suffix);
    if prefix >= end {
        return full.to_string();
    }
    let mut out = String::new();
    for line in &full_lines[..prefix] {
        out.push_str(line);
        out.push('\n');
    }
    let widget = full_lines[prefix..end].join("\n");
    out.push_str(&marked(style, &widget));
    for line in &full_lines[end..] {
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// `code` between the begin and the end marker of the widget part, each on a line of its own
/// with the indentation of the first line of `code`.
#[must_use]
pub fn marked(style: CommentStyle, code: &str) -> String {
    let indent: String = code
        .lines()
        .find(|l| !l.trim().is_empty())
        .into_iter()
        .flat_map(|l| l.chars().take_while(|c| c.is_whitespace()))
        .collect();
    let mut out = format!("{indent}{}\n", comment_line(style, WIDGET_BEGIN));
    out.push_str(code);
    if !code.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(&indent);
    out.push_str(&comment_line(style, WIDGET_END));
    out.push('\n');
    out
}

/// The lines between the widget markers (without them), or all of `code` when it has none.
#[must_use]
pub fn widget_part(code: &str) -> &str {
    let Some(begin) = code.find(WIDGET_BEGIN) else {
        return code;
    };
    let from = code[begin..].find('\n').map_or(code.len(), |n| begin + n + 1);
    let Some(end) = code[from..].find(WIDGET_END) else {
        return &code[from..];
    };
    // the end marker sits at the end of a line: the lines before it
    let to = code[..from + end].rfind('\n').map_or(from, |n| n + 1);
    &code[from..to.max(from)]
}

/// The default [`ExprSyntax::item_call_limitation`].
pub const ITEM_CALL_LIMITATION: &str =
    "calling a component's render function (component boundaries) is not implemented for this \
     language's printer yet";

/// How a [`ExprSyntax::method`] node lays out.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct MethodLayout {
    /// The node is tall: a chain of two or more methods, or a tall part.
    pub node_tall: bool,
    /// One of the method's own arguments is tall.
    pub args_tall: bool,
}

/// A part of an [`Expr::Concat`].
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum ConcatPart<'a> {
    /// Literal text.
    Lit(&'a str),
    /// An item parameter (a native string).
    Param(&'a Ident),
}

/// The parts of a `String` argument of an [`Expr::ItemCall`]: a literal, a
/// parameter, or the parts of a joined string.
#[must_use]
pub fn string_parts(e: &Expr) -> Vec<ConcatPart<'_>> {
    match e {
        Expr::Str(s) => alloc::vec![ConcatPart::Lit(s.as_str())],
        Expr::Param(i) => alloc::vec![ConcatPart::Param(i)],
        Expr::Concat(parts) => concat_parts(parts),
        _ => Vec::new(),
    }
}

/// The parts of an [`Expr::Concat`] (anything but a literal or a parameter
/// is left out; the lowering never produces it).
#[must_use]
pub fn concat_parts(parts: &[Expr]) -> Vec<ConcatPart<'_>> {
    parts
        .iter()
        .filter_map(|p| match p {
            Expr::Str(s) => Some(ConcatPart::Lit(s.as_str())),
            Expr::Param(i) => Some(ConcatPart::Param(i)),
            _ => None,
        })
        .collect()
}

/// Why `e` itself (a DOM node kind) cannot be printed in language `s`.
fn dom_node_limitation(s: &dyn ExprSyntax, e: &Expr) -> Option<String> {
    if !e.is_dom_node() {
        return None;
    }
    s.dom_limitation()
        .or_else(|| {
            if matches!(e, Expr::ItemCall { .. }) {
                s.item_call_limitation()
            } else {
                None
            }
        })
        .map(ToString::to_string)
}

/// Why `e` cannot be built in language `s`: the first [`Expr::Unsupported`]
/// or language [`ExprSyntax::limitation`] inside it, not looking into a
/// droppable list (that one drops its own bad items).
#[must_use]
pub fn blocker(s: &dyn ExprSyntax, e: &Expr) -> Option<String> {
    blocker_with(
        &|n| s.limitation(n).or_else(|| dom_node_limitation(s, n)),
        e,
    )
}

/// [`blocker`] for any limitation function (the statement-oriented printers
/// of [`linear`] have no [`ExprSyntax`]).
#[must_use]
pub fn blocker_with(limitation: &dyn Fn(&Expr) -> Option<String>, e: &Expr) -> Option<String> {
    if let Expr::Unsupported { what } = e {
        return Some(what.clone());
    }
    if let Some(r) = limitation(e) {
        return Some(r);
    }
    match e {
        Expr::Vec { ty, items, .. } => {
            if is_droppable_vec(ty) {
                None
            } else {
                items.iter().find_map(|i| blocker_with(limitation, i))
            }
        }
        Expr::Call { args, .. }
        | Expr::Variant { args, .. }
        | Expr::Concat(args)
        | Expr::ItemCall { args, .. } => args.iter().find_map(|a| blocker_with(limitation, a)),
        Expr::Method { recv, args, .. } => blocker_with(limitation, recv)
            .or_else(|| args.iter().find_map(|a| blocker_with(limitation, a))),
        Expr::Struct { fields, .. } => fields.iter().find_map(|(_, v)| blocker_with(limitation, v)),
        Expr::Int { .. } | Expr::Float { .. } | Expr::Bool(_) | Expr::Str(_) | Expr::Param(_) => {
            None
        }
        // Answered by the early return above.
        Expr::Unsupported { .. } => None,
    }
}

/// The items of a `Vec` node a printer emits: a droppable list drops the
/// items [`blocker`] rejects; any other list keeps everything (a blocked
/// value list blocks its parent instead).
#[must_use]
pub fn kept_items<'a>(s: &dyn ExprSyntax, ty: &str, items: &'a [Expr]) -> Vec<&'a Expr> {
    if is_droppable_vec(ty) {
        items.iter().filter(|i| blocker(s, i).is_none()).collect()
    } else {
        items.iter().collect()
    }
}

/// Returns why each item dropped from a droppable list inside `e` failed due to
/// a language limitation (lowering-level `Unsupported` notes are already in the
/// item's doc). Printers emit these as comments.
#[must_use]
pub fn limitation_notes(s: &dyn ExprSyntax, e: &Expr) -> Vec<String> {
    let mut out = Vec::new();
    e.walk(&mut |n| {
        if let Expr::Vec { ty, items, .. } = n {
            if is_droppable_vec(ty) {
                out.extend(
                    items
                        .iter()
                        .filter(|i| !i.contains_unsupported())
                        .filter_map(|i| blocker(s, i))
                        .map(|r| format!("dropped a value these bindings cannot build: {r}")),
                );
            }
        }
    });
    out
}

/// The comment lines of an item: its doc plus [`limitation_notes`].
#[must_use]
pub fn item_comments(s: &dyn ExprSyntax, item: &super::ir::Item) -> Vec<String> {
    let mut out = item.doc.clone();
    out.extend(limitation_notes(s, &item.value));
    out
}

/// `true` if the node lays out one child per line: a `Vec` with two or more
/// kept items, or any node containing a tall child.
#[must_use]
pub fn is_tall(s: &dyn ExprSyntax, e: &Expr) -> bool {
    match e {
        Expr::Vec { ty, items, .. } => {
            let kept = kept_items(s, ty, items);
            kept.len() >= 2 || kept.iter().any(|i| is_tall(s, i))
        }
        Expr::Call { args, .. } | Expr::Variant { args, .. } => args.iter().any(|a| is_tall(s, a)),
        Expr::Struct { fields, .. } => fields.iter().any(|(_, v)| is_tall(s, v)),
        // A chain of two or more builder methods is one link per line.
        Expr::Method { recv, args, .. } => {
            matches!(**recv, Expr::Method { .. })
                || is_tall(s, recv)
                || args.iter().any(|a| is_tall(s, a))
        }
        Expr::Int { .. }
        | Expr::Float { .. }
        | Expr::Bool(_)
        | Expr::Str(_)
        | Expr::Param(_)
        | Expr::Concat(_)
        | Expr::ItemCall { .. }
        | Expr::Unsupported { .. } => false,
    }
}

/// An item's value, or why this language cannot build it at all.
///
/// # Errors
/// The reason, in one line of text: the item is DOM construction in a language
/// without DOM export, or its value holds something this language's bindings
/// cannot build.
pub fn item_doc(s: &dyn ExprSyntax, item: &super::ir::Item) -> Result<Doc, String> {
    if let Some(reason) = item_dom_blocker(s, item) {
        return Err(reason);
    }
    blocker(s, &item.value).map_or_else(|| Ok(expr_doc_top(s, &item.value)), Err)
}

/// A DOM item (it takes parameters or builds a `Dom`) in a language whose
/// printer does not do DOM export: why it is not printed.
#[must_use]
pub fn item_dom_blocker(s: &dyn ExprSyntax, item: &super::ir::Item) -> Option<String> {
    if !dom::is_dom_item(item) {
        return None;
    }
    s.dom_limitation().map(ToString::to_string)
}

/// Formats a top-level droppable `Vec` as a native list (`open .. close`,
/// one item per line) for languages that do not wrap `CssPropertyWithConditionsVec`,
/// returning `None` if `e` is not such a `Vec`.
#[must_use]
pub fn native_list(s: &dyn ExprSyntax, e: &Expr, open: &str, close: &str) -> Option<Doc> {
    match e {
        Expr::Vec { ty, items, .. } if is_droppable_vec(ty) => {
            let docs: Vec<Doc> = kept_items(s, ty, items)
                .into_iter()
                .map(|i| expr_doc(s, i))
                .collect();
            let broken = !docs.is_empty();
            Some(Doc::list(open, docs, ", ", close, false, broken, true))
        }
        _ => None,
    }
}

/// The api.json class a by-value `self` method returns: a builder method
/// returns its own class, a widget's `dom()` the `Dom` it builds
/// (`ComponentCodegen::Call`'s finishing method).
#[must_use]
pub fn method_result_class<'a>(class: &'a str, method: &str) -> &'a str {
    if method == "dom" {
        "Dom"
    } else {
        class
    }
}

/// `true` if any node of the module is a struct literal (printers that
/// need a helper for struct literals emit it only then).
#[must_use]
pub fn uses_struct(m: &Module) -> bool {
    let mut found = false;
    for item in &m.items {
        item.value.walk(&mut |e| {
            if matches!(e, Expr::Struct { .. }) {
                found = true;
            }
        });
    }
    found
}

/// `true` if any node of the module matches `pred`.
#[must_use]
pub fn module_any(m: &Module, pred: &dyn Fn(&Expr) -> bool) -> bool {
    let mut found = false;
    for item in &m.items {
        item.value.walk(&mut |e| {
            if pred(e) {
                found = true;
            }
        });
    }
    found
}

/// Lay out `e` in language `s`.
#[must_use]
pub fn expr_doc(s: &dyn ExprSyntax, e: &Expr) -> Doc {
    expr_doc_inner(s, e, is_tall(s, e))
}

/// Like [`expr_doc`], but a non-empty top-level `Vec` (a style's property
/// list) is always one item per line.
#[must_use]
pub fn expr_doc_top(s: &dyn ExprSyntax, e: &Expr) -> Doc {
    let force = matches!(e, Expr::Vec { ty, items, .. } if !kept_items(s, ty, items).is_empty());
    expr_doc_inner(s, e, force || is_tall(s, e))
}

fn expr_doc_inner(s: &dyn ExprSyntax, e: &Expr, broken: bool) -> Doc {
    match e {
        Expr::Int { value, ty } => Doc::text(s.int(*value, *ty)),
        Expr::Float { text, ty } => Doc::text(s.float(text, *ty)),
        Expr::Bool(b) => Doc::text(s.boolean(*b)),
        Expr::Str(x) => s.string(x),
        Expr::Call {
            class,
            method,
            args,
        } => s.call(
            class,
            method,
            args.iter().map(|a| expr_doc(s, a)).collect(),
            broken,
        ),
        Expr::Variant {
            ty,
            shape,
            variant,
            args,
        } => s.variant(
            ty,
            *shape,
            variant,
            args.iter().map(|a| expr_doc(s, a)).collect(),
            broken,
        ),
        Expr::Struct { ty, fields } => s.strukt(
            ty,
            fields
                .iter()
                .map(|(k, v)| (k.clone(), s.field_value(v, expr_doc(s, v))))
                .collect(),
            broken,
        ),
        Expr::Vec { ty, elem, items } => s.vec(
            ty,
            elem,
            kept_items(s, ty, items)
                .into_iter()
                .map(|i| match i {
                    Expr::Str(x) => s.list_string(x),
                    other => expr_doc(s, other),
                })
                .collect(),
            broken,
        ),
        Expr::Unsupported { what } => s.unsupported(what),
        Expr::Method {
            recv,
            class,
            method,
            args,
        } => s.method(
            expr_doc(s, recv),
            class,
            method,
            args.iter().map(|a| expr_doc(s, a)).collect(),
            MethodLayout {
                node_tall: broken,
                args_tall: args.iter().any(|a| is_tall(s, a)),
            },
        ),
        Expr::Param(name) => s.param(name),
        Expr::Concat(parts) => s.concat(&concat_parts(parts)),
        Expr::ItemCall { item, params, args } => s.item_call(
            item,
            params,
            args.iter()
                .map(|a| s.native_string(&string_parts(a)))
                .collect(),
            broken,
        ),
    }
}

// ------------------------------------------------------------------ naming

/// The C-ABI variant-constructor method of `variant`.
///
/// The variant with its first character lowered (`MinContent` -> `minContent`),
/// plus `Variant` when that collides with a trait function every binding
/// recognizes by name (`Default` -> `defaultVariant`, `Clone` ->
/// `cloneVariant`). Mirrors `variant_constructor_method_name` in
/// `doc/src/codegen/v2/ir_builder.rs`.
#[must_use]
pub fn variant_ctor_method(variant: &str) -> String {
    let m = super::ir::lower_first(variant);
    if RESERVED_VARIANT_CTORS.contains(&m.as_str()) {
        format!("{m}Variant")
    } else {
        m
    }
}

static RESERVED_VARIANT_CTORS: &[&str] = &[
    "default",
    "delete",
    "clone",
    "partialEq",
    "partialCmp",
    "cmp",
    "hash",
    "createDefault",
    "toDbgString",
];

/// Escape `s` as the body of a double-quoted C-family string literal.
///
/// `\\`, `\"`, `\n`, `\r`, `\t`, other control / non-ASCII bytes as 3-digit
/// octal escapes (never `\x`, which would swallow following hex digits).
#[must_use]
pub fn c_escape(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'\\' => out.push_str("\\\\"),
            b'"' => out.push_str("\\\""),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b'\t' => out.push_str("\\t"),
            0x20..=0x7e => out.push(char::from(b)),
            _ => { let _ = write!(out, "\\{b:03o}"); },
        }
    }
    out
}

/// Escape `s` for a double-quoted literal of a language with backslash escapes.
///
/// `\\`, `\"`, `\n`, `\r`, `\t`, `extra` (e.g. `$` for Kotlin / Julia / V
/// interpolation) backslashed, every other non-printable or non-ASCII char
/// through `unicode(codepoint)` (e.g. U+00E9).
#[must_use]
pub fn escape_quoted(s: &str, extra: &[char], unicode: &dyn Fn(u32) -> String) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if extra.contains(&c) => {
                out.push('\\');
                out.push(c);
            }
            ' '..='~' => out.push(c),
            c => out.push_str(&unicode(u32::from(c))),
        }
    }
    out
}

/// `\u00e9` / `\U0001f600` (Python, C#, Java, JS, Kotlin, D, Go ...).
#[must_use]
pub fn unicode_u4(cp: u32) -> String {
    if cp < 0x1_0000 {
        format!("\\u{cp:04x}")
    } else {
        format!("\\U{cp:08x}")
    }
}

/// Formats `cp` as `\uXXXX`, using a UTF-16 surrogate pair above `U+FFFF`
/// for languages without `\U` escapes (Java, Kotlin).
#[must_use]
pub fn unicode_utf16(cp: u32) -> String {
    if cp < 0x1_0000 {
        format!("\\u{cp:04x}")
    } else {
        let v = cp - 0x1_0000;
        format!("\\u{:04x}\\u{:04x}", 0xD800 + (v >> 10), 0xDC00 + (v & 0x3FF))
    }
}

/// `\u{e9}` (Rust-, Swift-, Ruby-, Lua-style).
#[must_use]
pub fn unicode_braced(cp: u32) -> String {
    format!("\\u{{{cp:x}}}")
}

/// A double-quoted literal whose only escape is doubling the quote
/// (Pascal/Ada/VB/COBOL/Fortran/ALGOL style: `"say ""hi"""`). Non-ASCII
/// is kept (these compilers take UTF-8 source).
#[must_use]
pub fn doubled_quote(s: &str, quote: char) -> String {
    let mut out = String::new();
    out.push(quote);
    for c in s.chars() {
        if c == quote {
            out.push(quote);
        }
        out.push(c);
    }
    out.push(quote);
    out
}

/// `AzCssProperty_textColor` -> `az_css_property_text_color`,
/// `AzStyleTransform_matrix3D` -> `az_style_transform_matrix3_d`.
///
/// An `_` before every capital that follows a lowercase letter or a digit (the
/// rule of the Ruby / Lisp-style generators; `asCSlice` -> `as_cslice`).
#[must_use]
pub fn simple_snake(s: &str) -> String {
    let mut out = String::new();
    let mut prev_lower_or_digit = false;
    for c in s.chars() {
        if c.is_ascii_uppercase() {
            if prev_lower_or_digit {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
            prev_lower_or_digit = false;
        } else {
            out.push(c);
            prev_lower_or_digit = c.is_ascii_lowercase() || c.is_ascii_digit();
        }
    }
    out
}

/// The api.json parameter names of the multi-argument constructors the
/// lowerings emit (for languages with argument labels / keywords).
///
/// The CSS lowering's and the DOM lowering's (`azul_core::xml`'s semantic `Dom`
/// constructors). Every other constructor they emit takes at most one argument.
#[must_use]
pub fn call_param_names(class: &str, method: &str) -> &'static [&'static str] {
    match (class, method) {
        ("PixelValue", "from_metric") => &["metric", "value"],
        ("CssPropertyWithConditions", "with_condition") => &["property", "condition"],
        ("CssPropertyWithConditions", "with_conditions") => &["property", "conditions"],
        ("CssPropertyWithConditions", "on_os") => &["property", "os"],
        ("Dom", "create_a") => &["href", "text", "aria"],
        ("Dom", "create_a_no_a11y") => &["href", "label"],
        ("Dom", "create_button" | "create_summary_with_text") => &["text", "aria"],
        ("Dom", "create_label") => &["for_id", "text", "aria"],
        ("Dom", "create_label_no_a11y") => &["for_id", "text"],
        ("Dom", "create_input") => &["input_type", "name", "label", "aria"],
        ("Dom", "create_input_no_a11y") => &["input_type", "name", "label"],
        ("Dom", "create_textarea" | "create_select") => &["name", "label", "aria"],
        ("Dom", "create_textarea_no_a11y" | "create_select_no_a11y") => &["name", "label"],
        ("Dom", "create_option") => &["value", "text", "aria"],
        ("Dom", "create_option_no_a11y") => &["value", "text"],
        ("Dom", "create_optgroup") => &["label", "aria"],
        ("Dom", "create_table") => &["caption", "aria"],
        ("Dom", "create_progress_no_a11y") => &["value", "max"],
        ("Dom", "create_meter_no_a11y") => &["value", "min", "max"],
        _ => &[],
    }
}

/// The C type of the element of a `Vec` value: a number of the C ABI by its C name (`f32` is
/// `float`), any other element by its api.json class (`Az<Class>`).
#[must_use]
pub fn c_element_type(elem: &str) -> String {
    let prim = match elem {
        "u8" => "uint8_t",
        "u16" => "uint16_t",
        "u32" => "uint32_t",
        "u64" => "uint64_t",
        "usize" => "size_t",
        "i8" => "int8_t",
        "i16" => "int16_t",
        "i32" => "int32_t",
        "i64" => "int64_t",
        "isize" => "ptrdiff_t",
        "f32" => "float",
        "f64" => "double",
        "bool" => "bool",
        other => return format!("Az{other}"),
    };
    prim.to_string()
}

/// Make `text` safe inside a `/* .. */` block comment.
#[must_use]
pub fn block_comment_safe(text: &str) -> String {
    text.replace("*/", "* /")
}

/// Every api.json module the module's types live in (sorted), for printers
/// whose bindings are split into modules.
#[must_use]
pub fn used_api_modules(m: &Module) -> Vec<&'static str> {
    let mut mods: Vec<&'static str> = m
        .used_types()
        .iter()
        .filter_map(|t| super::lower_types::api_module(t))
        .collect();
    mods.sort_unstable();
    mods.dedup();
    mods
}

/// `true` if any float literal in the module is NaN or infinite.
#[must_use]
pub fn uses_nonfinite_float(m: &Module) -> bool {
    let mut found = false;
    for item in &m.items {
        item.value.walk(&mut |e| {
            if let Expr::Float { text, .. } = e {
                if text == "nan" || text.ends_with("inf") {
                    found = true;
                }
            }
        });
    }
    found
}

// ---------------------------------------------------------------- registry

/// Every language printer, in the order the docs list them.
#[must_use]
pub fn all() -> Vec<Box<dyn CodegenBackend>> {
    alloc::vec![
        Box::new(rust::Rust),
        Box::new(c::C),
        Box::new(cpp::Cpp),
        Box::new(python::Python),
        Box::new(csharp::CSharp),
        Box::new(java::Java),
        Box::new(kotlin::Kotlin),
        Box::new(scala::Scala),
        Box::new(go::Go),
        Box::new(swift::Swift),
        Box::new(node::Node),
        Box::new(ruby::Ruby),
        Box::new(php::Php),
        Box::new(lua::Lua),
        Box::new(zig::Zig),
        Box::new(nim::Nim),
        Box::new(d::D),
        Box::new(ocaml::OCaml),
        Box::new(haskell::Haskell),
        Box::new(julia::Julia),
        Box::new(pascal::Pascal),
        Box::new(ada::Ada),
        Box::new(algol68::Algol68),
        Box::new(cobol::Cobol),
        Box::new(crystal::Crystal),
        Box::new(fortran::Fortran),
        Box::new(freebasic::FreeBasic),
        Box::new(lisp::Lisp),
        Box::new(odin::Odin),
        Box::new(perl::Perl),
        Box::new(powershell::PowerShell),
        Box::new(racket::Racket),
        Box::new(red::Red),
        Box::new(smalltalk::Smalltalk),
        Box::new(v::V),
        Box::new(vb6::Vb6),
    ]
}

/// Look a printer up by its id or one of its aliases (`"c++"` -> `cpp`).
#[must_use]
pub fn by_name(name: &str) -> Option<Box<dyn CodegenBackend>> {
    let name = name.trim().to_ascii_lowercase();
    all()
        .into_iter()
        .find(|b| b.lang() == name || b.aliases().contains(&name.as_str()))
}

/// `[a, b]` -> `"a, b"` (for the error message of an unknown language).
#[must_use]
pub fn supported_list() -> String {
    all()
        .iter()
        .map(|b| b.lang().to_string())
        .collect::<Vec<_>>()
        .join(", ")
}
