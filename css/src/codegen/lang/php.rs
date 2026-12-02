//! PHP FFI code generator targeting `Azul.php` (`\Azul\Azul::lib()`).
//!
//! Emits style helpers, nested raw C DOM calls (since the PHP `Dom` wrapper cannot chain),
//! and `main.php` diagnostics (php-ffi cannot pass closures as C function pointers).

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
        dom::{is_dom_item, one_line, registration_note},
        escape_quoted, item_comments, item_doc, unicode_braced, variant_ctor_method, ConcatPart,
        ExprSyntax, MethodLayout,
    },
    lower_types::union_tag,
    CodegenBackend, GeneratedFile,
};

/// The PHP printer.
#[derive(Debug, Copy, Clone, Default)]
pub struct Php;

/// A single-quoted PHP literal (no `$` interpolation): `\\` and `\'` only.
fn php_str(s: &str) -> String {
    format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'"))
}

impl ExprSyntax for Php {
    fn int(&self, value: i128, _ty: Prim) -> String {
        value.to_string()
    }

    fn float(&self, text: &str, _ty: Prim) -> String {
        match text {
            "nan" => "NAN".to_string(),
            "inf" => "INF".to_string(),
            "-inf" => "-INF".to_string(),
            _ => text.to_string(),
        }
    }

    fn boolean(&self, b: bool) -> String {
        b.to_string()
    }

    fn string(&self, s: &str) -> Doc {
        Doc::text(format!("azul_str({})", php_str(s)))
    }

    fn call(&self, class: &str, method: &str, args: Vec<Doc>, broken: bool) -> Doc {
        Doc::call(format!("$L->Az{class}_{}", snake_to_lower_camel(method)), args, broken)
    }

    fn variant(&self, ty: &str, shape: EnumShape, variant: &str, args: Vec<Doc>, broken: bool) -> Doc {
        match shape {
            EnumShape::CLike => Doc::text(format!("$L->Az{ty}_{variant}")),
            EnumShape::Tagged => Doc::call(
                format!("$L->Az{ty}_{}", variant_ctor_method(variant)),
                args,
                broken,
            ),
            EnumShape::TaggedShadowed | EnumShape::Generic { .. } => {
                let tag = union_tag(ty, variant).unwrap_or(0);
                let mut all = vec![
                    Doc::text(php_str(&format!("Az{ty}"))),
                    Doc::text(php_str(variant)),
                    Doc::text(tag.to_string()),
                ];
                all.extend(args);
                Doc::call("azul_union", all, broken)
            }
        }
    }

    fn strukt(&self, ty: &str, fields: Vec<(String, Doc)>, broken: bool) -> Doc {
        let fields = fields
            .into_iter()
            .map(|(k, v)| Doc::cat(vec![Doc::text(format!("{} => ", php_str(&k))), v]))
            .collect();
        Doc::call(
            "azul_struct",
            vec![
                Doc::text(php_str(&format!("Az{ty}"))),
                Doc::list("[", fields, ", ", "]", false, broken, true),
            ],
            broken,
        )
    }

    fn vec(&self, ty: &str, elem: &str, items: Vec<Doc>, broken: bool) -> Doc {
        if items.is_empty() {
            return Doc::text(format!("$L->Az{ty}_create()"));
        }
        Doc::call(
            "azul_vec",
            vec![
                Doc::text(php_str(&format!("Az{ty}_copyFromPtr"))),
                Doc::text(php_str(&format!("Az{elem}"))),
                Doc::list("[", items, ", ", "]", false, broken, true),
            ],
            broken,
        )
    }

    fn unsupported(&self, what: &str) -> Doc {
        Doc::text(format!("null /* not expressible: {} */", super::block_comment_safe(what)))
    }
}

/// Formats `s` as a double-quoted PHP literal (`$` escaped, non-ASCII as `\u{..}`).
fn php_dq(s: &str) -> String {
    format!("\"{}\"", escape_quoted(s, &['$'], &unicode_braced))
}

/// A parameter's PHP variable (`$this` cannot be one).
fn php_param(name: &Ident) -> String {
    let n = name.snake();
    if n == "this" {
        "$this_".to_string()
    } else {
        format!("${n}")
    }
}

/// The syntax of DOM items: [`Php`]'s raw C API, with double-quoted string
/// literals (a DOM text is free text) and the DOM nodes.
#[derive(Debug, Copy, Clone, Default)]
struct PhpDom;

impl ExprSyntax for PhpDom {
    fn int(&self, value: i128, ty: Prim) -> String {
        Php.int(value, ty)
    }

    fn float(&self, text: &str, ty: Prim) -> String {
        Php.float(text, ty)
    }

    fn boolean(&self, b: bool) -> String {
        Php.boolean(b)
    }

    fn string(&self, s: &str) -> Doc {
        Doc::text(format!("azul_str({})", php_dq(s)))
    }

    fn call(&self, class: &str, method: &str, args: Vec<Doc>, broken: bool) -> Doc {
        Php.call(class, method, args, broken)
    }

    fn variant(&self, ty: &str, shape: EnumShape, variant: &str, args: Vec<Doc>, broken: bool) -> Doc {
        Php.variant(ty, shape, variant, args, broken)
    }

    fn strukt(&self, ty: &str, fields: Vec<(String, Doc)>, broken: bool) -> Doc {
        Php.strukt(ty, fields, broken)
    }

    fn vec(&self, ty: &str, elem: &str, items: Vec<Doc>, broken: bool) -> Doc {
        Php.vec(ty, elem, items, broken)
    }

    fn unsupported(&self, what: &str) -> Doc {
        Php.unsupported(what)
    }

    fn dom_limitation(&self) -> Option<&'static str> {
        None
    }

    /// `$L->AzDom_withChild(recv, child)`: the C API takes `self` as the
    /// first argument; a chain nests.
    fn method(&self, recv: Doc, class: &str, method: &str, args: Vec<Doc>, layout: MethodLayout) -> Doc {
        let mut all = vec![recv];
        all.extend(args);
        Doc::call(
            format!("$L->Az{class}_{}", snake_to_lower_camel(method)),
            all,
            layout.node_tall,
        )
    }

    fn param(&self, name: &Ident) -> Doc {
        Doc::text(format!("azul_str({})", php_param(name)))
    }

    fn concat(&self, parts: &[ConcatPart<'_>]) -> Doc {
        Doc::text(format!("azul_str({})", php_joined(parts)))
    }

    fn item_call_limitation(&self) -> Option<&'static str> {
        None
    }

    /// `render_card("Hi", $title)`: another function of the module.
    fn item_call(&self, item: &Ident, _params: &[Ident], args: Vec<Doc>, broken: bool) -> Doc {
        Doc::call(item.snake(), args, broken)
    }

    /// A PHP string argument: `"Hi"`, `$title`, `"by " . $author`.
    fn native_string(&self, parts: &[ConcatPart<'_>]) -> Doc {
        Doc::text(php_joined(parts))
    }
}

/// A PHP string joined from `parts` (`"by " . $author`).
fn php_joined(parts: &[ConcatPart<'_>]) -> String {
    if parts.is_empty() {
        return php_dq("");
    }
    parts
        .iter()
        .map(|p| match p {
            ConcatPart::Lit(s) => php_dq(s),
            ConcatPart::Param(i) => php_param(i),
        })
        .collect::<Vec<_>>()
        .join(" . ")
}

/// A DOM item: a function taking PHP strings that default to the values
/// the item was made with, returning the `AzDom` (an `FFI\CData`).
fn dom_item_fn(item: &Item) -> String {
    let mut out = String::new();
    for line in &item_comments(&PhpDom, item) {
        let _ = writeln!(out, "// {line}");
    }
    let name = item.name.snake();
    let params = item
        .params
        .iter()
        .map(|p| match &p.default {
            Some(Expr::Str(d)) => format!("string {} = {}", php_param(&p.name), php_dq(d)),
            _ => format!("string {}", php_param(&p.name)),
        })
        .collect::<Vec<_>>()
        .join(", ");
    match item_doc(&PhpDom, item) {
        Ok(doc) => { let _ = write!(
            out,
            "function {name}({params}): \\FFI\\CData\n{{\n    $L = \\Azul\\Azul::lib();\n    return \
             {};\n}}\n",
            render(&doc, "    ", 1)
        ); },
        Err(reason) => { let _ = write!(
            out,
            "// not expressible with the PHP bindings: {reason}\nfunction {name}({params})\n{{\n    \
             return null;\n}}\n"
        ); },
    }
    out
}

/// Why the PHP bindings cannot register a component library.
const NO_REGISTRATION: &str = "the PHP bindings cannot make one: the FFI binding's cdef declares \
                               that field void*, php-ffi cannot turn a PHP closure into a C \
                               function pointer (Azul::registerCallback throws for every callback \
                               kind), and the Zend extension (libazul's php-extension feature) \
                               wraps no ComponentDef";

/// Diagnostic lines written to stderr explaining why `main.php` cannot open a window.
static NO_APP: &[&str] = &[
    "No window opens: the PHP FFI binding registers every callback (the window's",
    "layout callback too) through Azul::registerCallback, which throws: php-ffi cannot",
    "turn a PHP closure into a C function pointer. The Zend extension (libazul built",
    "with the php-extension feature) runs apps, but it wraps only Dom, App, AppConfig,",
    "WindowCreateOptions and Button (no SmallAriaInfo) and cannot take the FFI values",
    "ui.php builds.",
];

/// The app's `main.php` around a DOM module (`m.app`) in `ui.php`: it
/// builds the window's content, then says why no window opens.
fn app_main(m: &Module) -> String {
    let Some(app) = &m.app else {
        return String::new();
    };
    let root = format!("{}()", app.root.snake());
    let body = if app.is_body {
        root
    } else {
        format!("$L->AzDom_withChild($L->AzDom_createBody(), {root})")
    };
    let message = NO_APP
        .iter()
        .map(|line| php_dq(&format!("{line}\n")))
        .collect::<Vec<_>>()
        .join("\n    . ");
    format!(
        "<?php\n// {} - generated by AzBuilder (azul-css codegen, PHP).\n// Copy \
         target/codegen/Azul.php and libazul here, then: php -d ffi.enable=1 main.php\nrequire_once \
         __DIR__ . \"/ui.php\";\n\n$L = \\Azul\\Azul::lib();\n// The window's content: what the \
         layout callback would return.\n$root = {body};\n$L->AzDom_delete(\\FFI::addr($root));\n\
         fwrite(STDERR, {message});\nexit(1);\n",
        one_line(&app.title)
    )
}

/// `azul_str` alone (a DOM module has no struct / union / Vec values).
/// Guarded: an export writes several modules (the app, one per component
/// library) that may be included together.
const DOM_HELPERS: &str = r#"// A PHP string as an AzString (a fresh copy at every use: the C calls take
// their AzString by value).
if (!function_exists("azul_str")) {
    function azul_str(string $s)
    {
        $L = \Azul\Azul::lib();
        $n = strlen($s);
        $bytes = $L->new("uint8_t[" . max(1, $n) . "]");
        \FFI::memcpy($bytes, $s, $n);
        return $L->AzString_fromUtf8($bytes, $n);
    }
}
"#;

const HELPERS: &str = r"function azul_struct(string $type, array $fields)
{
    $value = \Azul\Azul::lib()->new($type);
    foreach ($fields as $name => $field) {
        $value->$name = $field;
    }
    return $value;
}

function azul_union(string $type, string $variant, int $tag, $payload = null)
{
    $value = \Azul\Azul::lib()->new($type);
    $value->$variant->tag = $tag;
    if ($payload !== null) {
        $value->$variant->payload = $payload;
    }
    return $value;
}

// Copies the items into a C array; the C API clones them into the Vec.
function azul_vec(string $copy_fn, string $elem, array $items)
{
    $L = \Azul\Azul::lib();
    $n = count($items);
    $array = $L->new($elem . '[' . $n . ']');
    foreach ($items as $i => $item) {
        $array[$i] = $item;
    }
    return $L->$copy_fn($array, $n);
}

function azul_str(string $s)
{
    $L = \Azul\Azul::lib();
    $n = strlen($s);
    $bytes = $L->new('uint8_t[' . max(1, $n) . ']');
    \FFI::memcpy($bytes, $s, $n);
    return $L->AzString_fromUtf8($bytes, $n);
}
";

fn item_fn(item: &Item) -> String {
    let mut out = String::new();
    for line in &item_comments(&Php, item) {
        let _ = writeln!(out, "// {line}");
    }
    let name = item.name.snake();
    match item_doc(&Php, item) {
        Ok(doc) => { let _ = write!(
            out,
            "function {name}()\n{{\n    $L = \\Azul\\Azul::lib();\n    return {};\n}}\n",
            render(&doc, "    ", 1)
        ); },
        Err(reason) => { let _ = write!(
            out,
            "// not expressible with the PHP bindings: {reason}\nfunction {name}()\n{{\n    return \
             null;\n}}\n"
        ); },
    }
    out
}

impl CodegenBackend for Php {
    fn lang(&self) -> &'static str {
        "php"
    }

    fn display_name(&self) -> &'static str {
        "PHP"
    }

    fn extension(&self) -> &'static str {
        "php"
    }

    fn exports_dom(&self) -> bool {
        true
    }

    fn emit_module(&self, m: &Module) -> String {
        let mut out = String::from(
            "<?php\n// Generated by azul-css codegen (PHP). Do not edit by hand.\n// Needs the FFI \
             binding Azul.php (target/codegen) and `php -d ffi.enable=1`.\nrequire_once __DIR__ . \
             '/Azul.php';\n\n",
        );
        // A module without CSS values needs `azul_str` alone.
        let css = !m.is_dom() || m.items.iter().any(|i| !is_dom_item(i));
        out.push_str(if css { HELPERS } else { DOM_HELPERS });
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
                let _ = writeln!(out, "// {line}");
            }
        }
        out
    }

    fn emit_project_files(&self, m: &Module) -> Vec<GeneratedFile> {
        if m.app.is_some() {
            return vec![
                GeneratedFile {
                    path: "ui.php".to_string(),
                    contents: self.emit_module(m),
                },
                GeneratedFile {
                    path: "main.php".to_string(),
                    contents: app_main(m),
                },
            ];
        }
        let mut main = String::from(
            "<?php\n// Copy target/codegen/Azul.php and libazul here, then: php -d ffi.enable=1 \
             main.php\nrequire_once __DIR__ . '/styles.php';\n",
        );
        for item in &m.items {
            let name = item.name.snake();
            let _ = write!(
                main,
                "\n${name} = {name}();\necho '{name}: ' . ${name}->len . \" properties\\n\";\n"
            );
        }
        vec![
            GeneratedFile {
                path: "styles.php".to_string(),
                contents: self.emit_module(m),
            },
            GeneratedFile {
                path: "main.php".to_string(),
                contents: main,
            },
        ]
    }
}
