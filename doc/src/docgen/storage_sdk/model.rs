//! The neutral model of the Storage SDK examples.
//!
//! `api.txt` lists the planned API once. `use_cases.txt` lists the steps of every use case. This
//! module holds both in memory, checks the steps against the API and lowers them into [`Case`],
//! the form every language printer reads. A printer never sees text: it sees typed calls.

use std::collections::BTreeMap;

/// The type of an argument or of a field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ty {
    /// A string.
    Str,
    /// An unsigned 64 bit whole number.
    U64,
    /// A value of an enum of the API.
    Enum(String),
}

/// A named value of a class.
#[derive(Debug, Clone)]
pub struct Field {
    pub name: String,
    pub ty: Ty,
}

/// An argument of a function or a method.
#[derive(Debug, Clone)]
pub struct Param {
    pub name: String,
    pub ty: Ty,
}

/// What a call gives back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ret {
    /// Nothing.
    Unit,
    /// A value of a class.
    Class(String),
    /// A list of values of a class.
    List(String),
}

/// One function or method of a class.
#[derive(Debug, Clone)]
pub struct Method {
    pub name: String,
    /// True for a function of the type, false for a method of a value.
    pub is_static: bool,
    pub params: Vec<Param>,
    pub ret: Ret,
    /// True when the call can fail with a `StorageError`.
    pub fallible: bool,
}

/// A class of the API.
#[derive(Debug, Clone)]
pub struct Class {
    pub name: String,
    pub fields: Vec<Field>,
    pub methods: Vec<Method>,
}

/// An enum of the API with unit variants.
#[derive(Debug, Clone)]
pub struct EnumDef {
    pub name: String,
    pub variants: Vec<String>,
}

/// The whole planned API.
#[derive(Debug, Clone, Default)]
pub struct Api {
    pub enums: Vec<EnumDef>,
    pub classes: Vec<Class>,
}

/// The class of the error every failing call returns.
pub const ERROR_CLASS: &str = "StorageError";

impl Api {
    /// The class with this name.
    pub fn class(&self, name: &str) -> Option<&Class> {
        self.classes.iter().find(|c| c.name == name)
    }

    /// The enum with this name.
    pub fn enum_def(&self, name: &str) -> Option<&EnumDef> {
        self.enums.iter().find(|e| e.name == name)
    }

    /// The method `method` of class `class`.
    pub fn method(&self, class: &str, method: &str) -> Option<&Method> {
        self.class(class)?.methods.iter().find(|m| m.name == method)
    }

    /// The field `field` of class `class`.
    pub fn field(&self, class: &str, field: &str) -> Option<&Field> {
        self.class(class)?.fields.iter().find(|f| f.name == field)
    }
}

/// An argument of a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Arg {
    Str(String),
    Int(u64),
    Enum { ty: String, variant: String },
}

/// The thing a call is made on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Recv {
    /// A function of a type: `StorageClient.connect(..)`.
    Static(String),
    /// A method of a value: `client.open_space(..)`.
    Var(String),
}

/// A checked call.
#[derive(Debug, Clone)]
pub struct Call {
    pub recv: Recv,
    /// The class that owns the method.
    pub class: String,
    pub method: String,
    pub args: Vec<Arg>,
    /// The parameters of the method, in the order of `args`.
    pub params: Vec<Param>,
    pub ret: Ret,
    pub fallible: bool,
}

/// A part of a line that is printed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    /// Fixed text.
    Lit(String),
    /// A string field of a value.
    Str { var: String, field: String },
    /// A whole number field of a value.
    Int { var: String, field: String },
}

/// One step of a use case.
#[derive(Debug, Clone)]
pub enum Stmt {
    /// A call whose result is kept.
    Let { var: String, call: Call },
    /// A call whose result is not used.
    Do { call: Call },
    /// The steps of `body` for every `item` of the list `list`.
    Each {
        item: String,
        list: String,
        /// The class of the items.
        elem: String,
        body: Vec<Stmt>,
    },
    /// A printed line.
    Say { parts: Vec<Part> },
}

/// One use case, checked and ready to print.
#[derive(Debug, Clone)]
pub struct Case {
    pub id: String,
    pub title: String,
    pub text: String,
    pub steps: Vec<Stmt>,
}

impl Case {
    /// True when some step can fail, so that a printer has to show the handling of the error.
    pub fn has_fallible(&self) -> bool {
        fn any(steps: &[Stmt]) -> bool {
            steps.iter().any(|s| match s {
                Stmt::Let { call, .. } | Stmt::Do { call } => call.fallible,
                Stmt::Each { body, .. } => any(body),
                Stmt::Say { .. } => false,
            })
        }
        any(&self.steps)
    }

    /// The enums the steps use, once each, in the order of first use.
    pub fn enums_used(&self) -> Vec<String> {
        fn walk(steps: &[Stmt], out: &mut Vec<String>) {
            for s in steps {
                match s {
                    Stmt::Let { call, .. } | Stmt::Do { call } => {
                        for a in &call.args {
                            if let Arg::Enum { ty, .. } = a {
                                if !out.contains(ty) {
                                    out.push(ty.clone());
                                }
                            }
                        }
                    }
                    Stmt::Each { body, .. } => walk(body, out),
                    Stmt::Say { .. } => {}
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.steps, &mut out);
        out
    }
}

/// What a variable holds while the steps are checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VarTy {
    Class(String),
    List(String),
}

/// The variables of a use case with their types, in the order they were made.
pub type Scope = BTreeMap<String, VarTy>;
