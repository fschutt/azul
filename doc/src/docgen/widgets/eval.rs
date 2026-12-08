//! Evaluates the codegen IR of a widget definition with the real widget constructors.
//!
//! The snippets of the widgets page are printed from the IR of `azul_core::codegen` (one printer
//! per language). The preview of the same widget is built from the same IR: this module walks it
//! and calls `Button::create`, `with_button_type` and `dom`. The dispatch table (one arm per
//! constructor and builder method) is generated from api.json by `doc/build.rs`.

use core::any::Any;

use azul_core::dom::Dom;
use azul_css::{
    codegen::ir::{Expr, Module},
    AzString, StringVec,
};

/// A value of the evaluator: a literal of the IR or an object built by a call.
pub enum Value {
    Text(String),
    Bool(bool),
    Int(i128),
    Float(f64),
    /// The name of a variant of an enum without payload.
    Variant(String),
    List(Vec<Value>),
    /// The payload of a `Some` variant (an optional text).
    Some(Box<Value>),
    /// A widget or a `Dom`.
    Obj(Box<dyn Any>),
}

impl Value {
    /// An object value.
    pub fn obj<T: Any>(object: T) -> Self {
        Self::Obj(Box::new(object))
    }

    fn describe(&self) -> &'static str {
        match self {
            Self::Text(_) => "a text",
            Self::Bool(_) => "a bool",
            Self::Int(_) => "an integer",
            Self::Float(_) => "a number",
            Self::Variant(_) => "an enum variant",
            Self::List(_) => "a list",
            Self::Some(_) => "an optional value",
            Self::Obj(_) => "an object",
        }
    }
}

/// A number type the evaluator reads from a float literal.
pub trait FromFloat {
    fn from_float(v: f64) -> Self;
}

impl FromFloat for f32 {
    #[allow(clippy::cast_possible_truncation)]
    fn from_float(v: f64) -> Self {
        v as f32
    }
}

impl FromFloat for f64 {
    fn from_float(v: f64) -> Self {
        v
    }
}

/// The arguments of one call, read in order and converted to the types the callee takes.
pub struct Args {
    values: std::vec::IntoIter<Value>,
    context: &'static str,
}

impl Args {
    pub fn new(values: Vec<Value>, context: &'static str) -> Self {
        Self {
            values: values.into_iter(),
            context,
        }
    }

    fn next(&mut self) -> Result<Value, String> {
        self.values
            .next()
            .ok_or_else(|| format!("{}: too few arguments", self.context))
    }

    fn mismatch(&self, wanted: &str, got: &Value) -> String {
        format!(
            "{}: {wanted} expected, got {}",
            self.context,
            got.describe()
        )
    }

    pub fn text(&mut self) -> Result<AzString, String> {
        match self.next()? {
            Value::Text(s) => Ok(AzString::from(s.as_str())),
            other => Err(self.mismatch("a text", &other)),
        }
    }

    pub fn bool(&mut self) -> Result<bool, String> {
        match self.next()? {
            Value::Bool(b) => Ok(b),
            other => Err(self.mismatch("a bool", &other)),
        }
    }

    pub fn int<T: TryFrom<i128>>(&mut self) -> Result<T, String> {
        match self.next()? {
            Value::Int(i) => {
                T::try_from(i).map_err(|_| format!("{}: {i} is out of range", self.context))
            }
            other => Err(self.mismatch("an integer", &other)),
        }
    }

    #[allow(clippy::cast_precision_loss)]
    pub fn float<T: FromFloat>(&mut self) -> Result<T, String> {
        match self.next()? {
            Value::Float(f) => Ok(T::from_float(f)),
            Value::Int(i) => Ok(T::from_float(i as f64)),
            other => Err(self.mismatch("a number", &other)),
        }
    }

    pub fn variant(&mut self, enum_name: &str) -> Result<String, String> {
        match self.next()? {
            Value::Variant(v) => Ok(v),
            other => Err(self.mismatch(&format!("a variant of {enum_name}"), &other)),
        }
    }

    /// An `OptionString`: the variant `None`, or a `Some` holding a text.
    pub fn option_text(&mut self) -> Result<azul_css::OptionString, String> {
        match self.next()? {
            Value::Variant(v) if v == "None" => Ok(azul_css::OptionString::None),
            Value::Some(inner) => match *inner {
                Value::Text(s) => Ok(azul_css::OptionString::Some(AzString::from(s.as_str()))),
                other => Err(self.mismatch("a text inside the option", &other)),
            },
            other => Err(self.mismatch("an optional text", &other)),
        }
    }

    pub fn text_list(&mut self) -> Result<StringVec, String> {
        match self.next()? {
            Value::List(items) => {
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    match item {
                        Value::Text(s) => out.push(AzString::from(s.as_str())),
                        other => return Err(self.mismatch("a text in the list", &other)),
                    }
                }
                Ok(StringVec::from_vec(out))
            }
            other => Err(self.mismatch("a list of texts", &other)),
        }
    }

    pub fn float_list(&mut self) -> Result<azul_css::corety::F32Vec, String> {
        match self.next()? {
            Value::List(items) => {
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    match item {
                        Value::Float(f) => out.push(f32::from_float(f)),
                        Value::Int(i) => out.push(f32::from_float(i as f64)),
                        other => return Err(self.mismatch("a number in the list", &other)),
                    }
                }
                Ok(azul_css::corety::F32Vec::from_vec(out))
            }
            other => Err(self.mismatch("a list of numbers", &other)),
        }
    }

    pub fn dom(&mut self) -> Result<Dom, String> {
        match self.next()? {
            Value::Obj(object) => take::<Dom>(object, "Dom"),
            other => Err(self.mismatch("a Dom", &other)),
        }
    }

    /// An object of type `T`: a struct built by another call.
    pub fn item<T: Any>(&mut self) -> Result<T, String> {
        match self.next()? {
            Value::Obj(object) => take::<T>(object, std::any::type_name::<T>()),
            other => Err(self.mismatch("an object", &other)),
        }
    }

    /// A list of objects of type `T`.
    pub fn items<T: Any>(&mut self) -> Result<Vec<T>, String> {
        match self.next()? {
            Value::List(values) => {
                let mut out = Vec::with_capacity(values.len());
                for value in values {
                    match value {
                        Value::Obj(object) => {
                            out.push(take::<T>(object, std::any::type_name::<T>())?);
                        }
                        other => return Err(self.mismatch("an object in the list", &other)),
                    }
                }
                Ok(out)
            }
            other => Err(self.mismatch("a list of objects", &other)),
        }
    }

    /// Fails when the call got more arguments than the callee takes.
    pub fn finish(self) -> Result<(), String> {
        if self.values.len() > 0 {
            return Err(format!("{}: too many arguments", self.context));
        }
        Ok(())
    }
}

/// The object `recv` as a `T`.
pub fn take<T: Any>(recv: Box<dyn Any>, class: &str) -> Result<T, String> {
    recv.downcast::<T>()
        .map(|b| *b)
        .map_err(|_| format!("a {class} was expected"))
}

include!(concat!(env!("OUT_DIR"), "/widget_dispatch.rs"));

/// Calls the constructor `class::method`.
///
/// # Errors
/// The class or the method is unknown to the evaluator, or an argument has the wrong type.
pub fn construct(class: &str, method: &str, args: Vec<Value>) -> Result<Value, String> {
    // The one constructor whose api.json body is more than a call: it parses a color.
    if class == "ColorU" && method == "from_str" {
        let mut a = Args::new(args, "ColorU::from_str");
        let text = a.text()?;
        a.finish()?;
        return azul_css::props::basic::color::parse_css_color(text.as_str())
            .map(Value::obj)
            .map_err(|_| format!("{:?} is not a color", text.as_str()));
    }
    construct_generated(class, method, args)
}

/// Calls the by-value method `class::method` on `recv`.
///
/// # Errors
/// The class or the method is unknown to the evaluator, `recv` is no `class`, or an argument has
/// the wrong type.
pub fn apply(
    class: &str,
    method: &str,
    recv: Box<dyn Any>,
    args: Vec<Value>,
) -> Result<Value, String> {
    // `with_css` takes the style as `style.as_str()`: more than a plain call, so it has no
    // generated arm.
    if class == "Dom" && method == "with_css" {
        let mut a = Args::new(args, "Dom::with_css");
        let object = take::<Dom>(recv, "Dom")?;
        let style = a.text()?;
        a.finish()?;
        return Ok(Value::obj(object.with_css(style.as_str())));
    }
    apply_generated(class, method, recv, args)
}

/// The value of an IR expression.
///
/// # Errors
/// The expression names a class or method the evaluator has no arm for, or an argument of the
/// wrong type; the message says which.
pub fn eval(expr: &Expr) -> Result<Value, String> {
    match expr {
        Expr::Int { value, .. } => Ok(Value::Int(*value)),
        Expr::Float { text, .. } => text
            .parse::<f64>()
            .map(Value::Float)
            .map_err(|_| format!("{text:?} is not a number")),
        Expr::Bool(b) => Ok(Value::Bool(*b)),
        Expr::Str(s) => Ok(Value::Text(s.clone())),
        Expr::Variant { variant, args, .. } if args.is_empty() => {
            Ok(Value::Variant(variant.clone()))
        }
        Expr::Variant { variant, args, .. } if variant == "Some" && args.len() == 1 => {
            eval(&args[0]).map(|value| Value::Some(Box::new(value)))
        }
        Expr::Vec { items, .. } => items
            .iter()
            .map(eval)
            .collect::<Result<Vec<_>, _>>()
            .map(Value::List),
        Expr::Call {
            class,
            method,
            args,
        } => {
            let args = args.iter().map(eval).collect::<Result<Vec<_>, _>>()?;
            construct(class, method, args)
        }
        Expr::Method {
            recv,
            class,
            method,
            args,
        } => {
            let recv = match eval(recv)? {
                Value::Obj(object) => object,
                other => {
                    return Err(format!(
                        "{class}::{method} was called on {}",
                        other.describe()
                    ))
                }
            };
            let args = args.iter().map(eval).collect::<Result<Vec<_>, _>>()?;
            // A widget that draws what an app hands in gets sample data just before it builds
            // its DOM, and the box of the stage after; the code on the page stays the plain
            // widget.
            if method != "dom" {
                return apply(class, method, recv, args);
            }
            let recv = super::fixtures::prepare(class, recv)?;
            super::fixtures::place(class, apply(class, method, recv, args)?)
        }
        Expr::Concat(parts) => {
            let mut out = String::new();
            for part in parts {
                match eval(part)? {
                    Value::Text(s) => out.push_str(&s),
                    other => return Err(format!("a text was expected, got {}", other.describe())),
                }
            }
            Ok(Value::Text(out))
        }
        Expr::Unsupported { what } => Err(format!("cannot build {what}")),
        other => Err(format!("the evaluator does not build {other:?}")),
    }
}

/// The `Dom` the last item of `module` builds (the item the lowering puts last is the one
/// the page asked for).
///
/// # Errors
/// The module has no item without parameters, or its value is not a `Dom`; see [`eval`].
pub fn eval_dom(module: &Module) -> Result<Dom, String> {
    let item = module
        .items
        .last()
        .ok_or_else(|| "the module has no item".to_string())?;
    if !item.params.is_empty() {
        return Err("the last item of the module takes parameters".to_string());
    }
    match eval(&item.value)? {
        Value::Obj(object) => take::<Dom>(object, "Dom"),
        other => Err(format!("a Dom was expected, got {}", other.describe())),
    }
}
