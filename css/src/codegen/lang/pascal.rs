//! Free Pascal code generator targeting the `Azul` unit (`azul.pas`).
//!
//! Emits statement-based style builders, `TDom` wrapper expressions, component library
//! registration, and `main.pas` app entry points.

use alloc::{
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};
use core::fmt::Write;

use super::linear::{item_blocker, linear_comments, lower_to_statements, LinearSyntax};
use crate::codegen::{
    doc::{render, Doc},
    ir::{
        capitalize, snake_to_lower_camel, snake_to_upper_camel, ComponentSpec, EnumShape, Expr, Ident,
        Item, LibrarySpec, Module, Prim,
    },
    lang::{
        dom::{
            is_dom_item, one_line, optional_or_unit_limitation, wrapper_struct_limitation,
        },
        doubled_quote, item_comments, item_doc, uses_nonfinite_float, variant_ctor_method,
        ConcatPart, ExprSyntax, MethodLayout,
    },
    CodegenBackend, GeneratedFile,
};

/// The Pascal printer.
#[derive(Debug, Copy, Clone, Default)]
pub struct Pascal;

static KEYWORDS: &[&str] = &[
    "and", "array", "as", "asm", "begin", "case", "class", "const", "constructor", "destructor",
    "div", "do", "downto", "else", "end", "except", "exports", "file", "finalization",
    "finally", "for", "function", "goto", "if", "implementation", "in", "inherited",
    "initialization", "inline", "interface", "is", "label", "library", "mod", "nil", "not",
    "object", "of", "on", "operator", "or", "out", "packed", "procedure", "program", "property",
    "raise", "record", "repeat", "resourcestring", "self", "set", "shl", "shr", "string", "then",
    "threadvar", "to", "try", "type", "unit", "until", "uses", "var", "while", "with", "xor",
];

fn ident(name: &str) -> String {
    if KEYWORDS.contains(&name.to_ascii_lowercase().as_str()) {
        format!("{name}_")
    } else {
        name.to_string()
    }
}

impl LinearSyntax for Pascal {
    fn int(&self, value: i128, _ty: Prim) -> String {
        value.to_string()
    }

    fn float(&self, text: &str, _ty: Prim) -> String {
        match text {
            "nan" => "NaN".to_string(),
            "inf" => "Infinity".to_string(),
            "-inf" => "NegInfinity".to_string(),
            _ => text.to_string(),
        }
    }

    fn boolean(&self, b: bool) -> String {
        String::from(if b { "True" } else { "False" })
    }

    fn clike(&self, ty: &str, variant: &str) -> String {
        format!("TAz{ty}.{}", ident(variant))
    }

    fn type_name(&self, ty: &str) -> String {
        format!("TAz{ty}")
    }

    fn array_type(&self, elem: &str, n: usize) -> String {
        format!("array[0..{}] of TAz{elem}", n.saturating_sub(1))
    }

    fn call(&self, target: &str, class: &str, method: &str, args: &[String]) -> Vec<String> {
        let f = format!("Az{class}{}", snake_to_upper_camel(method));
        vec![format!("{target} := {};", pascal_call(&f, args))]
    }

    fn variant_call(&self, target: &str, ty: &str, variant: &str, args: &[String]) -> Vec<String> {
        let f = format!("Az{ty}{}", capitalize(&variant_ctor_method(variant)));
        vec![format!("{target} := {};", pascal_call(&f, args))]
    }

    fn union(
        &self,
        target: &str,
        _ty: &str,
        variant: &str,
        tag: usize,
        payload: Option<&str>,
    ) -> Vec<String> {
        let mut out = vec![
            format!("FillChar({target}, SizeOf({target}), 0);"),
            format!("{target}.Tag := {tag};"),
        ];
        if let Some(p) = payload {
            out.push(format!("{target}.Payload_{variant} := {p};"));
        }
        out
    }

    fn set_field(&self, target: &str, _ty: &str, field: &str, value: &str) -> String {
        format!("{target}.{} := {value};", ident(field))
    }

    fn set_elem(&self, arr: &str, index: usize, value: &str) -> String {
        format!("{arr}[{index}] := {value};")
    }

    fn vec_from_array(&self, target: &str, ty: &str, _elem: &str, arr: &str, count: &str) -> Vec<String> {
        vec![format!("{target} := Az{ty}CopyFromPtr(@{arr}[0], {count});")]
    }

    fn vec_empty(&self, target: &str, ty: &str) -> Vec<String> {
        vec![format!("{target} := Az{ty}Create;")]
    }

    fn string(&self, target: &str, s: &str) -> Vec<String> {
        vec![format!("{target} := azul_string_from({});", doubled_quote(s, '\''))]
    }
}

fn pascal_call(f: &str, args: &[String]) -> String {
    if args.is_empty() {
        f.to_string()
    } else {
        format!("{f}({})", args.join(", "))
    }
}

fn item_fn(item: &Item) -> (String, String) {
    let name = item.name.upper_camel();
    let ty = format!("TAz{}", item.ty);
    let decl = format!("function {name}: {ty};");
    let mut out = String::new();
    if let Some(reason) = item_blocker(&Pascal, item) {
        let _ = write!(
            out,
            "{{ not expressible with the Pascal bindings: {} }}\n{decl}\nbegin\n  \
             FillChar(Result, SizeOf(Result), 0);\nend;\n",
            reason.replace('}', ")")
        );
        return (decl, out);
    }
    let st = lower_to_statements(&Pascal, &item.value);
    for line in linear_comments(item, &st) {
        let _ = writeln!(out, "{{ {} }}", line.replace('}', ")"));
    }
    out.push_str(&decl);
    out.push('\n');
    if !st.decls.is_empty() {
        out.push_str("var\n");
        for (n, t) in &st.decls {
            let _ = writeln!(out, "  {n}: {t};");
        }
    }
    out.push_str("begin\n");
    for s in &st.body {
        let _ = writeln!(out, "  {s}");
    }
    let _ = write!(out, "  Result := {};\nend;\n", st.result);
    (decl, out)
}

// DOM export

/// Reserved besides [`KEYWORDS`] where a generated name stands alone
/// (`is_pascal_reserved` in `lang_pascal/mod.rs`).
static RESERVED_EXTRA: &[&str] = &["absolute", "external"];

/// The names a constructor of a wrapper class is kept off
/// (`is_pascal_method_shadow` in `lang_pascal/mod.rs`).
static METHOD_SHADOWS: &[&str] = &[
    "result", "len", "cap", "clone", "create", "delete", "free", "raw", "wrap", "destroy", "ptr",
    "string", "self", "tag", "get", "set", "id", "value",
];

/// `true` for a Pascal reserved word (any case).
fn is_reserved(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    KEYWORDS.contains(&lower.as_str()) || RESERVED_EXTRA.contains(&lower.as_str())
}

/// Constructor `_with_<arg>` suffixes that fold into an overload of the base constructor.
static FOLDED_ARGS: &[&str] = &["_with_text", "_with_title", "_with_scope"];

/// The `create_<x>_with_text` whose argument is not `text`
/// (`create_code_with_text(code)` stays `TDom.CodeWithText`).
static FOLD_EXCEPTIONS: &[&str] = &["code_with_text"];

/// The api.json classes of the DOM lowering that have no wrapper class in the Pascal binding (it
/// wraps only the classes with a `_delete` export): a plain record, built by the raw function.
///
/// A test of the docgen (`pascal_wraps_exactly_the_classes_with_a_delete_export`) keeps this list
/// equal to the classes of the widgets that have no `_delete` export in api.json.
pub static NO_WRAPPER_CLASSES: &[&str] = &[
    "AdornerFrame",
    "AdornerGuide",
    "AdornerItem",
    "AudioConfig",
    "CameraConfig",
    "CellGridCellRef",
    "CellGridSize",
    "ChartPoint",
    "CodeViewPosition",
    "ColorU",
    "DatePickerState",
    "DateRangePickerView",
    "DateRepeatRule",
    "FrameConsumer",
    "GaugeBand",
    "MoneyLocale",
    "ScreenCaptureConfig",
];

/// The arguments of a raw function of the binding: a text is a Pascal string, which the raw
/// functions take as an `AzString` (`azul_string_from`).
fn raw_args(args: Vec<Doc>) -> Vec<Doc> {
    args.into_iter()
        .map(|a| {
            let is_text = matches!(&a, Doc::Text(t) if t.starts_with('\'') || t.starts_with('#'));
            if is_text {
                Doc::call("azul_string_from", vec![a], false)
            } else {
                a
            }
        })
        .collect()
}

/// Maps a static `api.json` method name to its Pascal wrapper-class constructor
/// (`create_p_with_text` -> `P`, `create_div` -> `Div_`, `label` -> `CreateLabel`).
fn pas_ctor(method: &str) -> String {
    if method == "create" || method == "new" {
        return "Create".to_string();
    }
    let Some(rest) = method
        .strip_prefix("create_")
        .or_else(|| method.strip_prefix("new_"))
    else {
        return format!("Create{}", snake_to_upper_camel(method));
    };
    let base = if FOLD_EXCEPTIONS.contains(&rest) {
        rest
    } else {
        FOLDED_ARGS
            .iter()
            .find_map(|s| rest.strip_suffix(*s))
            .unwrap_or(rest)
    };
    let name = snake_to_upper_camel(base);
    if is_reserved(&name) || METHOD_SHADOWS.contains(&name.to_ascii_lowercase().as_str()) {
        format!("{name}_")
    } else {
        name
    }
}

/// The wrapper-class method of api.json `method` (`idiomatic_method_name`
/// in `lang_pascal/wrappers.rs`): `PascalCase`, `_X` after a `TObject`
/// member, `_` after a reserved word (`with_child` -> `WithChild`).
fn pas_method(method: &str) -> String {
    let name = snake_to_upper_camel(method);
    if matches!(
        name.as_str(),
        "ToString" | "Equals" | "GetHashCode" | "Free" | "Destroy" | "ClassName" | "ClassType"
            | "Dispatch"
    ) {
        return format!("{name}_X");
    }
    if is_reserved(&name) {
        return format!("{name}_");
    }
    name
}

/// Formats `s` as an ASCII Pascal string literal, encoding non-ASCII UTF-8 bytes as `#$xx`.
fn pas_str(s: &str) -> String {
    let mut out = String::new();
    let mut quoted = false;
    for b in s.bytes() {
        if (0x20..=0x7e).contains(&b) {
            if !quoted {
                out.push('\'');
                quoted = true;
            }
            if b == b'\'' {
                out.push('\'');
            }
            out.push(char::from(b));
        } else {
            if quoted {
                out.push('\'');
                quoted = false;
            }
            let _ = write!(out, "#${b:02X}");
        }
    }
    if quoted {
        out.push('\'');
    }
    if out.is_empty() {
        out.push_str("''");
    }
    out
}

/// `s` inside a `{ .. }` comment.
fn pas_comment(s: &str) -> String {
    s.replace('}', ")")
}

/// An item's function name.
fn pas_item_name(name: &Ident) -> String {
    ident(&name.upper_camel())
}

/// Resolves parameter names, appending `_` on collisions with reserved words,
/// body identifiers, or earlier parameters (case-insensitively).
fn pas_params(item: &Item) -> Vec<(Ident, String)> {
    let mut taken: Vec<String> = vec![
        "result".to_string(),
        "tdom".to_string(),
        "tsmallariainfo".to_string(),
        pas_item_name(&item.name).to_ascii_lowercase(),
    ];
    item.value.walk(&mut |e| {
        if let Expr::ItemCall { item: callee, .. } = e {
            taken.push(pas_item_name(callee).to_ascii_lowercase());
        }
    });
    item.params
        .iter()
        .map(|p| {
            let mut n = p.name.upper_camel();
            while is_reserved(&n) || taken.contains(&n.to_ascii_lowercase()) {
                n.push('_');
            }
            taken.push(n.to_ascii_lowercase());
            (p.name.clone(), n)
        })
        .collect()
}

/// The DOM of one item through the wrapper classes (`TDom`,
/// `TSmallAriaInfo`): one expression, a chain of the builder methods.
struct PascalDom {
    /// Each parameter's Pascal name.
    params: Vec<(Ident, String)>,
}

impl PascalDom {
    fn name_of(&self, name: &Ident) -> String {
        self.params
            .iter()
            .find(|(i, _)| i == name)
            .map_or_else(|| ident(&name.upper_camel()), |(_, n)| n.clone())
    }
}

impl ExprSyntax for PascalDom {
    fn int(&self, value: i128, ty: Prim) -> String {
        LinearSyntax::int(&Pascal, value, ty)
    }

    fn float(&self, text: &str, ty: Prim) -> String {
        LinearSyntax::float(&Pascal, text, ty)
    }

    fn boolean(&self, b: bool) -> String {
        LinearSyntax::boolean(&Pascal, b)
    }

    fn string(&self, s: &str) -> Doc {
        Doc::text(pas_str(s))
    }

    fn call(&self, class: &str, method: &str, args: Vec<Doc>, broken: bool) -> Doc {
        // A class without a `_delete` export has no wrapper class: the binding builds it with the
        // raw function and passes the record (`AzColorU_fromStr`).
        if NO_WRAPPER_CLASSES.contains(&class) {
            return Doc::call(
                format!("Az{class}_{}", snake_to_lower_camel(method)),
                raw_args(args),
                broken,
            );
        }
        let f = format!("T{class}.{}", pas_ctor(method));
        if args.is_empty() {
            Doc::text(f)
        } else {
            Doc::call(f, args, broken)
        }
    }

    /// An enum member of the binding's own enum type (`TAzButtonType.Primary`); an optional text
    /// is the raw `TAzOptionString` the wrapper constructors take.
    fn variant(&self, ty: &str, shape: EnumShape, variant: &str, args: Vec<Doc>, broken: bool) -> Doc {
        match (shape, variant) {
            (EnumShape::CLike, _) => Doc::text(format!("TAz{ty}.{variant}")),
            (_, "Some") => Doc::call(
                format!("Az{ty}_some"),
                args.into_iter()
                    .map(|a| Doc::call("azul_string_from", vec![a], false))
                    .collect(),
                broken,
            ),
            _ => Doc::text(format!("Az{ty}_none")),
        }
    }

    // Never reached: `limitation` rejects a struct literal.
    fn strukt(&self, _ty: &str, _fields: Vec<(String, Doc)>, _broken: bool) -> Doc {
        Doc::text("nil")
    }

    /// `TStringVec.FromList(['a', 'b'])`: the open array every Vec class takes.
    fn vec(&self, ty: &str, _elem: &str, items: Vec<Doc>, broken: bool) -> Doc {
        Doc::cat(vec![
            Doc::text(format!("T{ty}.FromList(")),
            Doc::list("[", items, ", ", "]", false, broken, false),
            Doc::text(")"),
        ])
    }

    fn unsupported(&self, _what: &str) -> Doc {
        Doc::text("nil")
    }

    fn limitation(&self, e: &Expr) -> Option<String> {
        optional_or_unit_limitation(e)
            .or_else(|| wrapper_struct_limitation(e))
            .or_else(|| match e {
                Expr::Variant { ty, shape, .. } if *shape != EnumShape::CLike && ty != "OptionString" => {
                    Some(format!(
                        "{ty}: the Pascal wrapper constructors take only an optional text as a raw \
                         option record"
                    ))
                }
                _ => None,
            })
    }

    fn dom_limitation(&self) -> Option<&'static str> {
        None
    }

    fn method(&self, recv: Doc, class: &str, method: &str, args: Vec<Doc>, layout: MethodLayout) -> Doc {
        // a record without a wrapper class has no methods: the raw function takes it first
        if NO_WRAPPER_CLASSES.contains(&class) {
            let mut all = vec![recv];
            all.extend(raw_args(args));
            return Doc::call(
                format!("Az{class}_{}", snake_to_lower_camel(method)),
                all,
                layout.args_tall,
            );
        }
        let m = format!(".{}", pas_method(method));
        let link = if args.is_empty() {
            Doc::text(m)
        } else {
            Doc::call(m, args, layout.args_tall)
        };
        Doc::chained(recv, link)
    }

    fn param(&self, name: &Ident) -> Doc {
        Doc::text(self.name_of(name))
    }

    fn concat(&self, parts: &[ConcatPart<'_>]) -> Doc {
        Doc::text(
            parts
                .iter()
                .map(|p| match p {
                    ConcatPart::Lit(s) => pas_str(s),
                    ConcatPart::Param(i) => self.name_of(i),
                })
                .collect::<Vec<_>>()
                .join(" + "),
        )
    }

    fn item_call_limitation(&self) -> Option<&'static str> {
        None
    }

    /// `RenderCard('Hi', Title)`: another function of the unit (its
    /// interface declares them all); the arguments are the default
    /// `native_string` (Pascal strings, as the wrapper classes take).
    fn item_call(&self, item: &Ident, _params: &[Ident], args: Vec<Doc>, broken: bool) -> Doc {
        let f = pas_item_name(item);
        if args.is_empty() {
            Doc::text(f)
        } else {
            Doc::call(f, args, broken)
        }
    }
}

/// A DOM item: a function of `const` strings (the trailing ones default to
/// the values the item was made with) returning the `TDom` it builds.
fn dom_item_fn(item: &Item) -> (String, String) {
    let syntax = PascalDom {
        params: pas_params(item),
    };
    let name = pas_item_name(&item.name);
    // A default only where every later parameter has one too.
    let mut first_default = item.params.len();
    while first_default > 0 && matches!(item.params[first_default - 1].default, Some(Expr::Str(_))) {
        first_default -= 1;
    }
    let params: Vec<String> = item
        .params
        .iter()
        .zip(&syntax.params)
        .enumerate()
        .map(|(i, (p, (_, n)))| match &p.default {
            Some(Expr::Str(d)) if i >= first_default => format!("const {n}: string = {}", pas_str(d)),
            _ => format!("const {n}: string"),
        })
        .collect();
    let ty = format!("T{}", item.ty);
    let decl = if params.is_empty() {
        format!("function {name}: {ty};")
    } else {
        format!("function {name}({}): {ty};", params.join("; "))
    };
    let mut out = String::new();
    for line in &item_comments(&syntax, item) {
        let _ = writeln!(out, "{{ {} }}", pas_comment(line));
    }
    match item_doc(&syntax, item) {
        Ok(doc) => { let _ = write!(
            out,
            "{decl}\nbegin\n  Result := {};\nend;\n",
            render(&doc, "  ", 1)
        ); },
        Err(reason) => { let _ = write!(
            out,
            "{{ not expressible with the Pascal bindings: {} }}\n{decl}\nbegin\n  Result := \
             nil;\nend;\n",
            pas_comment(&reason)
        ); },
    }
    (decl, out)
}

/// Emits data-model string field helper routines for parameterized components.
const REGISTRATION_HELPERS: &str = r"
{ The String value of the data-model field Name, or Fallback (tag 1 is
  Some of TAzOptionComponentDefaultValue and String of
  TAzComponentDefaultValue). }
function AzModelString(Model: PAzComponentDataModel; const Name: string; const Fallback: string): string;
var
  Field: PAzComponentDataField;
  Index: SizeUInt;
  FieldName: string;
begin
  Result := Fallback;
  Field := Model^.fields.ptr_;
  Index := 0;
  while Index < Model^.fields.len_ do
  begin
    SetString(FieldName, Field^.name.vec.ptr_, Field^.name.vec.len_);
    if (FieldName = Name) and (Field^.default_value.Tag = 1)
      and (Field^.default_value.Payload_Some.Tag = 1) then
    begin
      Result := azul_string_to(Field^.default_value.Payload_Some.Payload_String_);
      Exit;
    end;
    Inc(Field);
    Inc(Index);
  end;
end;

{ A String field of a component's data model. }
function AzStringField(const Name: string; const Value: string; const Description: string): TAzComponentDataField;
begin
  Result.name := azul_string_from(Name);
  Result.field_type := AzComponentFieldType_string;
  Result.default_value := AzOptionComponentDefaultValue_some(
    AzComponentDefaultValue_string(azul_string_from(Value)));
  Result.required := False;
  Result.description := azul_string_from(Description);
end;
";

/// One component of the library: what is written for it, and the call that makes its
/// `ComponentDef`.
fn pascal_component(s: &mut String, lib: &LibrarySpec, c: &ComponentSpec, item: &Item) -> String {
    let item_fn = pas_item_name(&item.name);
    let cn = Ident::from_text(&c.name).upper_camel();
    let call = |args: Vec<String>, sep: &str| {
        if args.is_empty() {
            item_fn.clone()
        } else {
            format!("{item_fn}({})", args.join(sep))
        }
    };
    // The render function's own names must not hide the item's function.
    let local = |n: &str| {
        if n.eq_ignore_ascii_case(&item_fn) {
            format!("{n}_")
        } else {
            n.to_string()
        }
    };
    let (def, model, map, dom) = (local("Def"), local("Model"), local("Map"), local("Dom"));
    let defaults: Vec<String> = item.params.iter().map(|p| pas_str(p.default_text())).collect();
    let _ = write!(
        s,
        "\n{{ `{}` with its default arguments. }}\nfunction {item_fn}Default: TDom;\nbegin\n  \
         Result := {};\nend;\n",
        pas_comment(&one_line(&format!("{}:{}", lib.name, c.name))),
        call(defaults, ", ")
    );
    let reads: Vec<String> = item
        .params
        .iter()
        .map(|p| {
            format!(
                "\n    AzModelString({model}, {}, {})",
                pas_str(&p.name.snake()),
                pas_str(p.default_text())
            )
        })
        .collect();
    let _ = write!(
        s,
        "\nfunction {cn}RenderFn({def}: PAzComponentDef; {model}: PAzComponentDataModel; {map}: \
         PAzComponentMap): TAzResultStyledDomRenderDomError; cdecl;\nvar\n  {dom}: \
         TDom;\nbegin\n  {dom} := {};\n  Result := \
         AzResultStyledDomRenderDomError_ok(AzStyledDom_createFromDom({dom}.Release));\n  \
         {dom}.Free;\nend;\n",
        call(reads, ",")
    );
    let n = item.params.len();
    let _ = writeln!(s, "\nfunction {cn}Def: TAzComponentDef;");
    if n > 0 {
        let _ = write!(
            s,
            "var\n  Fields: array[0..{}] of TAzComponentDataField;\n  Index: Integer;\n",
            n - 1
        );
    }
    s.push_str("begin\n");
    let _ = writeln!(
        s,
        "  Result.id_ := AzComponentId_create(azul_string_from({}), azul_string_from({}));",
        pas_str(&lib.name),
        pas_str(&c.name)
    );
    let _ = writeln!(s, "  Result.display_name := azul_string_from({});", pas_str(&c.display_name));
    let _ = writeln!(s, "  Result.description := azul_string_from({});", pas_str(&c.description));
    let _ = writeln!(s, "  {{ The CSS is applied per node by {item_fn}. }}");
    s.push_str("  Result.css := azul_string_from('');\n");
    s.push_str("  Result.source := TAzComponentSource.UserDefined;\n");
    let _ = writeln!(s, "  Result.data_model.name := azul_string_from({});", pas_str(&c.data_model));
    let _ = writeln!(
        s,
        "  Result.data_model.description := azul_string_from({});",
        pas_str(&c.data_model_description)
    );
    if n == 0 {
        s.push_str("  Result.data_model.fields := AzComponentDataFieldVec_create;\n");
    } else {
        for (i, p) in item.params.iter().enumerate() {
            let desc = c.field_descriptions.get(i).map_or("", String::as_str);
            let _ = writeln!(
                s,
                "  Fields[{i}] := AzStringField({}, {}, {});",
                pas_str(&p.name.snake()),
                pas_str(p.default_text()),
                pas_str(desc)
            );
        }
        let _ = writeln!(
            s,
            "  Result.data_model.fields := AzComponentDataFieldVec_copyFromPtr(@Fields[0], \
             {n});\n  {{ copyFromPtr cloned them. }}\n  for Index := 0 to {} do\n    \
             AzComponentDataField_delete(@Fields[Index]);",
            n - 1
        );
    }
    let _ = writeln!(s, "  Result.render_fn := @{cn}RenderFn;");
    s.push_str(
        "  Result.codegen := AzComponentCodegen_renderFunction;\n  Result.render_fn_source := \
         AzOptionString_none;\nend;\n",
    );
    format!("{cn}Def")
}

/// Generates component library registration interface and implementation for `lib`
/// (per-component wrappers, `cdecl` render functions, and `Register<Library>Library`).
fn registration(m: &Module, lib: &LibrarySpec) -> (String, String) {
    let lib_fn = format!("Register{}Library", Ident::from_text(&lib.name).upper_camel());
    let decl = format!("function {lib_fn}: TAzComponentLibrary; cdecl;");
    let comps: Vec<_> = lib
        .components
        .iter()
        .filter_map(|c| m.item(&c.item).map(|i| (c, i)))
        .collect();
    let mut s = String::from("\n{ -- registration -- }\n");
    if comps.iter().any(|(_, i)| !i.params.is_empty()) {
        s.push_str(REGISTRATION_HELPERS);
    }
    let mut defs: Vec<String> = Vec::new();
    for (c, item) in &comps {
        defs.push(pascal_component(&mut s, lib, c, item));
    }
    let n = defs.len();
    let _ = writeln!(
        s,
        "\n{{ The component library `{}`: hand AzAppConfig_addComponentLibrary a\n  \
         TAzRegisterComponentLibraryFn whose cb is @{lib_fn} (ctx: AzOptionRefAny_none). \
         }}\n{decl}",
        pas_comment(&one_line(&lib.name))
    );
    if n > 0 {
        let _ = write!(
            s,
            "var\n  Defs: array[0..{}] of TAzComponentDef;\n  Index: Integer;\n",
            n - 1
        );
    }
    s.push_str("begin\n");
    for (i, d) in defs.iter().enumerate() {
        let _ = writeln!(s, "  Defs[{i}] := {d};");
    }
    let _ = writeln!(s, "  Result.name := azul_string_from({});", pas_str(&lib.name));
    let _ = writeln!(s, "  Result.version := azul_string_from({});", pas_str(&lib.version));
    s.push_str("  Result.description := azul_string_from('Exported from AzBuilder');\n");
    if n == 0 {
        s.push_str("  Result.components := AzComponentDefVec_create;\n");
    } else {
        let _ = writeln!(
            s,
            "  Result.components := AzComponentDefVec_copyFromPtr(@Defs[0], {n});\n  {{ \
             copyFromPtr cloned them. }}\n  for Index := 0 to {} do\n    \
             AzComponentDef_delete(@Defs[Index]);",
            n - 1
        );
    }
    s.push_str(
        "  Result.exportable := True;\n  Result.modifiable := False;\n  Result.data_models := \
         AzComponentDataModelVec_create;\n  Result.enum_models := \
         AzComponentEnumModelVec_create;\nend;\n",
    );
    (decl, s)
}

/// How the generated `main.pas` is built, in the comment at its top.
const BUILD: &str = "fpc -Mdelphi -Fl. -k-L. -k-lazul main.pas && ./main";

/// Linux build note added to `main.pas`: `-Aas` avoids fpc 3.2's ELF section limit on `azul.pas`.
const LINUX_NOTE: &str =
    "Linux: add -Aas (azul.pas has more object sections than fpc 3.2's ELF writer can number).";

/// The app's `main.pas` around a DOM module (`m.app`) in unit `Ui`.
fn app_main(m: &Module) -> String {
    let Some(app) = &m.app else {
        return String::new();
    };
    let root = format!("Ui.{}", pas_item_name(&app.root));
    let body = if app.is_body {
        root
    } else {
        format!("TDom.Body.WithChild({root})")
    };
    format!(
        "{{ {} - generated by AzBuilder (azul-css codegen, Pascal).\n  Copy \
         target/codegen/azul.pas and libazul here, then:\n    {BUILD}\n  {LINUX_NOTE} }}\nprogram \
         Main;\n\n{{$mode delphi}}\n\nuses Azul, Ui;\n\ntype\n  {{ \
         The app's data: the layout callback gets it back. }}\n  TAppData = class(TObject)\n  \
         end;\n\nfunction Layout(Model: TAppData; Info: TAzLayoutCallbackInfo): TDom;\nbegin\n  \
         Result := {body};\nend;\n\nvar\n  App: TAzApp<TAppData>;\nbegin\n  App := \
         TAzApp<TAppData>.Create(TAppData.Create, Layout);\n  App.Window.Title := {};\n  \
         App.Run;\n  App.Free;\nend.\n",
        pas_comment(&one_line(&app.title)),
        pas_str(&app.title)
    )
}

impl CodegenBackend for Pascal {
    fn lang(&self) -> &'static str {
        "pascal"
    }

    fn aliases(&self) -> &'static [&'static str] {
        &["fpc", "freepascal", "delphi"]
    }

    fn display_name(&self) -> &'static str {
        "Pascal"
    }

    fn extension(&self) -> &'static str {
        "pas"
    }

    fn exports_dom(&self) -> bool {
        true
    }

    fn emit_module(&self, m: &Module) -> String {
        let fns: Vec<(String, String)> = m
            .items
            .iter()
            .map(|i| if is_dom_item(i) { dom_item_fn(i) } else { item_fn(i) })
            .collect();
        let reg = m.library.as_ref().map(|lib| registration(m, lib));
        let unit = if m.is_dom() { "Ui" } else { "Styles" };
        // `Math` spells the non-finite floats of CSS values.
        let css = !m.is_dom() || m.items.iter().any(|i| !is_dom_item(i));
        let uses = if css || uses_nonfinite_float(m) {
            "Math, Azul"
        } else {
            "Azul"
        };
        let mut out = format!(
            "{{ Generated by azul-css codegen (Pascal). Do not edit by hand. }}\nunit \
             {unit};\n\n{{$mode delphi}}\n\ninterface\n\nuses {uses};\n\n"
        );
        for (decl, _) in &fns {
            out.push_str(decl);
            out.push('\n');
        }
        if let Some((decl, _)) = &reg {
            out.push_str(decl);
            out.push('\n');
        }
        out.push_str("\nimplementation\n");
        for (_, body) in &fns {
            out.push('\n');
            out.push_str(body);
        }
        if let Some((_, body)) = &reg {
            out.push_str(body);
        }
        out.push_str("\nend.\n");
        out
    }

    fn emit_project_files(&self, m: &Module) -> Vec<GeneratedFile> {
        if m.app.is_some() {
            return vec![
                GeneratedFile {
                    path: "ui.pas".to_string(),
                    contents: self.emit_module(m),
                },
                GeneratedFile {
                    path: "main.pas".to_string(),
                    contents: app_main(m),
                },
            ];
        }
        let mut main = format!(
            "{{ Copy target/codegen/azul.pas and libazul here, then:\n    {BUILD}\n  {LINUX_NOTE} \
             }}\nprogram Main;\n\n{{$mode delphi}}\n\nuses Azul, Styles;\n\nvar\n"
        );
        for item in &m.items {
            let _ = writeln!(main, "  {}Value: TAz{};", item.name.upper_camel(), item.ty);
        }
        main.push_str("begin\n");
        for item in &m.items {
            let name = item.name.upper_camel();
            let _ = write!(
                main,
                "  {name}Value := {name};\n  WriteLn('{name}: ', {name}Value.len, ' properties');\n"
            );
        }
        main.push_str("end.\n");
        vec![
            GeneratedFile {
                path: "styles.pas".to_string(),
                contents: self.emit_module(m),
            },
            GeneratedFile {
                path: "main.pas".to_string(),
                contents: main,
            },
        ]
    }
}
