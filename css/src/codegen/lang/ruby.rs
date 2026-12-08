//! Ruby code generator for the `ffi`-gem bindings (`target/codegen/azul.rb`,
//! `doc/src/codegen/v2/lang_ruby`).
//!
//! Uses `Azul::Native` (`N`) and `AzulCodegen` helpers for structs/unions/vecs alongside
//! `Azul::Dom` wrapper chains (`lang_ruby/wrappers.rs`) inside `module AzulUi`.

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
        dom::{
            is_dom_item, one_line, optional_or_unit_limitation, registration_note,
            wrapper_struct_limitation, WrapperDom, WrapperDomSyntax,
        },
        escape_quoted, item_comments, item_doc, simple_snake, unicode_braced, variant_ctor_method,
        ConcatPart, ExprSyntax, MethodLayout,
    },
    lower_types::{is_c_like_enum, union_tag},
    CodegenBackend, GeneratedFile,
};

/// The Ruby printer.
#[derive(Debug, Copy, Clone, Default)]
pub struct Ruby;

/// `N.az_css_property_text_color` for `CssProperty::text_color`.
fn native_fn(class: &str, c_method: &str) -> String {
    format!("N.{}", simple_snake(&format!("Az{class}_{c_method}")))
}

impl ExprSyntax for Ruby {
    fn int(&self, value: i128, _ty: Prim) -> String {
        value.to_string()
    }

    fn float(&self, text: &str, _ty: Prim) -> String {
        match text {
            "nan" => "Float::NAN".to_string(),
            "inf" => "Float::INFINITY".to_string(),
            "-inf" => "-Float::INFINITY".to_string(),
            _ => text.to_string(),
        }
    }

    fn boolean(&self, b: bool) -> String {
        b.to_string()
    }

    fn string(&self, s: &str) -> Doc {
        Doc::text(format!(
            "Azul._az_string(\"{}\")",
            escape_quoted(s, &['#'], &unicode_braced)
        ))
    }

    fn call(&self, class: &str, method: &str, args: Vec<Doc>, broken: bool) -> Doc {
        Doc::call(native_fn(class, &snake_to_lower_camel(method)), args, broken)
    }

    fn variant(&self, ty: &str, shape: EnumShape, variant: &str, args: Vec<Doc>, broken: bool) -> Doc {
        match shape {
            EnumShape::CLike => Doc::text(format!("N::Az{ty}::{variant}")),
            EnumShape::Tagged => Doc::call(native_fn(ty, &variant_ctor_method(variant)), args, broken),
            EnumShape::TaggedShadowed | EnumShape::Generic { .. } => {
                let tag = union_tag(ty, variant).unwrap_or(0);
                let mut all = vec![
                    Doc::text(format!("N::Az{ty}")),
                    Doc::text(format!(":{variant}")),
                    Doc::text(tag.to_string()),
                ];
                all.extend(args);
                Doc::call("AzulCodegen.union", all, broken)
            }
        }
    }

    fn strukt(&self, ty: &str, fields: Vec<(String, Doc)>, broken: bool) -> Doc {
        let mut all = vec![Doc::text(format!("N::Az{ty}"))];
        all.extend(
            fields
                .into_iter()
                .map(|(k, v)| Doc::cat(vec![Doc::text(format!("{k}: ")), v])),
        );
        Doc::call("AzulCodegen.struct", all, broken)
    }

    fn vec(&self, ty: &str, elem: &str, items: Vec<Doc>, broken: bool) -> Doc {
        if items.is_empty() {
            return Doc::text(format!("{}()", native_fn(ty, "create")));
        }
        let klass = if is_c_like_enum(elem) {
            "nil".to_string()
        } else {
            format!("N::Az{elem}")
        };
        let mut all = vec![
            Doc::text(format!(":{}", simple_snake(&format!("Az{ty}_copyFromPtr")))),
            Doc::text(klass),
        ];
        all.extend(items);
        Doc::call("AzulCodegen.vec", all, broken)
    }

    fn unsupported(&self, what: &str) -> Doc {
        Doc::text(format!("raise({:?})", format!("not expressible: {what}")))
    }
}

/// Ruby's keywords, as the generator lists them (`RUBY_RESERVED` in
/// `lang_ruby/wrappers.rs`): a method or parameter named like one gets a
/// trailing `_` there, and a parameter here.
static RESERVED: &[&str] = &[
    "alias", "and", "begin", "break", "case", "class", "def", "defined", "do", "else", "elsif",
    "end", "ensure", "false", "for", "if", "in", "module", "next", "nil", "not", "or", "redo",
    "rescue", "retry", "return", "self", "super", "then", "true", "undef", "unless", "until",
    "when", "while", "yield",
];

/// `name`, or `name_` when it is a Ruby keyword (the generator's rule for
/// method and argument names).
fn ruby_name(name: &str) -> String {
    if RESERVED.contains(&name) {
        format!("{name}_")
    } else {
        name.to_string()
    }
}

/// A parameter's Ruby name.
fn ruby_param(name: &Ident) -> String {
    ruby_name(&name.snake())
}

/// A double-quoted Ruby string (`#` escaped: no interpolation).
fn ruby_str(s: &str) -> String {
    format!("\"{}\"", escape_quoted(s, &['#'], &unicode_braced))
}

/// The DOM through the wrapper classes (`Azul::Dom`, `Azul::SmallAriaInfo`).
#[derive(Debug, Copy, Clone, Default)]
struct RubyDom;

impl WrapperDomSyntax for RubyDom {
    fn base(&self) -> &dyn ExprSyntax {
        &Ruby
    }

    fn native_string(&self, s: &str) -> Doc {
        Doc::text(ruby_str(s))
    }

    /// `Azul::Dom.create_div` (no parentheses without arguments, like the
    /// bindings' hello world), `Azul::Dom.create_h2_with_text(..)`.
    fn factory(&self, class: &str, method: &str, args: Vec<Doc>, broken: bool) -> Doc {
        let name = format!("Azul::{class}.{}", ruby_name(method));
        if args.is_empty() {
            Doc::text(name)
        } else {
            Doc::call(name, args, broken)
        }
    }

    fn method(&self, recv: Doc, _class: &str, method: &str, args: Vec<Doc>, layout: MethodLayout) -> Doc {
        Doc::chained(
            recv,
            Doc::call(format!(".{}", ruby_name(method)), args, layout.args_tall),
        )
    }

    fn variant(&self, ty: &str, shape: EnumShape, variant: &str, args: Vec<Doc>, _broken: bool) -> Doc {
        match (shape, variant) {
            (EnumShape::CLike, _) => Doc::text(format!("Azul::{ty}::{variant}")),
            (_, "Some") => args.into_iter().next().unwrap_or_else(|| Doc::text("nil")),
            _ => Doc::text("nil"),
        }
    }

    fn list(&self, ty: &str, _elem: &str, items: Vec<Doc>, broken: bool) -> Doc {
        if items.is_empty() {
            return Doc::text(format!("Azul::{ty}.create"));
        }
        Doc::cat(vec![
            Doc::text(format!("Azul::{ty}.from_list(")),
            Doc::list("[", items, ", ", "]", false, broken, true),
            Doc::text(")"),
        ])
    }

    fn limitation(&self, e: &Expr) -> Option<String> {
        optional_or_unit_limitation(e).or_else(|| wrapper_struct_limitation(e))
    }

    fn param(&self, name: &Ident) -> Doc {
        Doc::text(ruby_param(name))
    }

    /// String interpolation.
    fn concat(&self, parts: &[ConcatPart<'_>]) -> Doc {
        let mut out = String::from("\"");
        for p in parts {
            match p {
                ConcatPart::Lit(s) => out.push_str(&escape_quoted(s, &['#'], &unicode_braced)),
                ConcatPart::Param(i) => { let _ = write!(out, "#{{{}}}", ruby_param(i)); },
            }
        }
        out.push('"');
        Doc::text(out)
    }

    fn item_call_limitation(&self) -> Option<&'static str> {
        None
    }

    /// `render_card("Hi", title)`: another module function (named like
    /// `dom_item_fn` names it); inside a `def self.` body `self` is the
    /// module, so the bare call resolves.
    fn item_call(&self, item: &Ident, _params: &[Ident], args: Vec<Doc>, broken: bool) -> Doc {
        Doc::call(item.snake(), args, broken)
    }
}

/// A DOM item: a module function taking Ruby strings that default to the
/// values the item was made with.
fn dom_item_fn(item: &Item) -> String {
    let syntax = WrapperDom(RubyDom);
    let mut out = String::new();
    for line in &item_comments(&syntax, item) {
        let _ = writeln!(out, "  # {line}");
    }
    let name = item.name.snake();
    let params = if item.params.is_empty() {
        String::new()
    } else {
        let list = item
            .params
            .iter()
            .map(|p| match &p.default {
                Some(Expr::Str(d)) => format!("{} = {}", ruby_param(&p.name), ruby_str(d)),
                _ => ruby_param(&p.name),
            })
            .collect::<Vec<_>>()
            .join(", ");
        format!("({list})")
    };
    match item_doc(&syntax, item) {
        Ok(doc) => { let _ = write!(
            out,
            "  def self.{name}{params}\n    {}\n  end\n",
            render(&doc, "  ", 2)
        ); },
        Err(reason) => { let _ = write!(
            out,
            "  # not expressible with the Ruby bindings: {reason}\n  def self.{name}{params}\n    \
             nil\n  end\n"
        ); },
    }
    out
}

/// Why the Ruby bindings cannot register a component library.
const NO_REGISTRATION: &str = "the Ruby bindings cannot make one: they declare the FFI callback \
                               az_component_render_fn with a :pointer return (the generator types \
                               every non-primitive callback return that way), so no Ruby block \
                               can return the ResultStyledDomRenderDomError by value, and \
                               ComponentDef / ComponentLibrary have no factory";

/// The module a module's functions live in.
fn module_name(m: &Module) -> &'static str {
    if m.is_dom() {
        "AzulUi"
    } else {
        "AzulStyles"
    }
}

/// The app's `main.rb` around a DOM module (`m.app`) in `ui.rb`.
fn app_main(m: &Module) -> String {
    let Some(app) = &m.app else {
        return String::new();
    };
    let root = format!("{}.{}", module_name(m), app.root.snake());
    let body = if app.is_body {
        root
    } else {
        format!("Azul::Dom.create_body.with_child({root})")
    };
    format!(
        "# {} - generated by AzBuilder (azul-css codegen, Ruby).\n# Copy target/codegen/azul.rb \
         and libazul next to this file, then: ruby -I. main.rb\nrequire_relative \"ui\"\n\n# The \
         app's data: the layout callback gets it back.\nclass AppData\nend\n\nlayout = lambda do \
         |_data, _info|\n  {body}\nend\n\nwindow = \
         Azul::WindowCreateOptions.create_with_layout(layout).with(window_state: {{ title: {} \
         }})\napp = Azul::App.create(AppData.new, Azul::AppConfig.create)\napp.run(window)\n",
        one_line(&app.title),
        ruby_str(&app.title)
    )
}

/// The project's `Gemfile`.
const GEMFILE: &str = "source 'https://rubygems.org'\n\ngem 'ffi'\n";

const HELPERS: &str = r"module AzulCodegen
  N = Azul::Native

  # An FFI struct from field values; a nested struct is copied into its field.
  def self.struct(klass, **fields)
    s = klass.new
    fields.each do |name, value|
      if value.is_a?(FFI::Struct)
        s.pointer.put_bytes(klass.offset_of(name), value.pointer.read_bytes(value.size))
      else
        s[name] = value
      end
    end
    s
  end

  # A tagged union: the tag plus the variant's payload (copied in).
  def self.union(klass, variant, tag, payload = nil)
    u = klass.new
    u[:tag] = tag
    unless payload.nil?
      arm = u[:payload][variant]
      if payload.is_a?(FFI::Struct)
        arm.pointer.put_bytes(arm.class.offset_of(:payload), payload.pointer.read_bytes(payload.size))
      else
        arm[:payload] = payload
      end
    end
    u
  end

  # Copies the items into native memory; the C API clones them into the Vec.
  def self.vec(copy_fn, klass, *items)
    size = klass.nil? ? 4 : klass.size
    buf = FFI::MemoryPointer.new(:uint8, size * items.size)
    items.each_with_index do |item, i|
      if klass.nil?
        buf.put_int32(i * size, item)
      else
        buf.put_bytes(i * size, item.pointer.read_bytes(size))
      end
    end
    N.public_send(copy_fn, buf, items.size)
  end
end
";

fn item_fn(item: &Item) -> String {
    let mut out = String::new();
    for line in &item_comments(&Ruby, item) {
        let _ = writeln!(out, "  # {line}");
    }
    let name = item.name.snake();
    match item_doc(&Ruby, item) {
        Ok(doc) => { let _ = write!(
            out,
            "  def self.{name}\n    {}\n  end\n",
            render(&doc, "  ", 2)
        ); },
        Err(reason) => { let _ = write!(
            out,
            "  # not expressible with the Ruby bindings: {reason}\n  def self.{name}\n    nil\n  \
             end\n"
        ); },
    }
    out
}

impl CodegenBackend for Ruby {
    fn lang(&self) -> &'static str {
        "ruby"
    }

    fn aliases(&self) -> &'static [&'static str] {
        &["rb"]
    }

    fn display_name(&self) -> &'static str {
        "Ruby"
    }

    fn extension(&self) -> &'static str {
        "rb"
    }

    fn exports_dom(&self) -> bool {
        true
    }

    fn emit_module(&self, m: &Module) -> String {
        // The raw-layer helpers (and `N`) serve CSS values only.
        let css = !m.is_dom() || m.items.iter().any(|i| !is_dom_item(i));
        let mut out = String::from(
            "# Generated by azul-css codegen (Ruby). Do not edit by hand.\nrequire 'azul'\n\n",
        );
        if css {
            out.push_str(HELPERS);
            out.push('\n');
        }
        let _ = writeln!(out, "module {}", module_name(m));
        if css {
            out.push_str("  N = Azul::Native\n");
        }
        for (i, item) in m.items.iter().enumerate() {
            if css || i > 0 {
                out.push('\n');
            }
            if is_dom_item(item) {
                out.push_str(&dom_item_fn(item));
            } else {
                out.push_str(&item_fn(item));
            }
        }
        out.push_str("end\n");
        if let Some(lib) = &m.library {
            out.push('\n');
            for line in registration_note(lib, NO_REGISTRATION) {
                let _ = writeln!(out, "# {line}");
            }
        }
        out
    }

    fn emit_project_files(&self, m: &Module) -> Vec<GeneratedFile> {
        if m.app.is_some() {
            return vec![
                GeneratedFile {
                    path: "Gemfile".to_string(),
                    contents: GEMFILE.to_string(),
                },
                GeneratedFile {
                    path: "ui.rb".to_string(),
                    contents: self.emit_module(m),
                },
                GeneratedFile {
                    path: "main.rb".to_string(),
                    contents: app_main(m),
                },
            ];
        }
        let mut main = String::from(
            "# Copy target/codegen/azul.rb and libazul next to this file, then: ruby -I. \
             main.rb\nrequire_relative 'styles'\n",
        );
        for item in &m.items {
            let name = item.name.snake();
            let _ = write!(
                main,
                "\n{name} = AzulStyles.{name}\nputs \"{name}: #{{{name}[:len]}} properties\"\n"
            );
        }
        vec![
            GeneratedFile {
                path: "Gemfile".to_string(),
                contents: GEMFILE.to_string(),
            },
            GeneratedFile {
                path: "styles.rb".to_string(),
                contents: self.emit_module(m),
            },
            GeneratedFile {
                path: "main.rb".to_string(),
                contents: main,
            },
        ]
    }
}
