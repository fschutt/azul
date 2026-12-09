//! What a scan of one file produces, and the compact records the index keeps of it.

use crate::strings::Interner;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Lang {
    Rust,
    Go,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Kind {
    Mod = 1,
    Fn = 2,
    Struct = 3,
    Enum = 4,
    Union = 5,
    Trait = 6,
    Impl = 7,
    TypeAlias = 8,
    Const = 9,
    Static = 10,
    Macro = 11,
    Field = 12,
    Variant = 13,
    /// Go: the `package` clause.
    Package = 14,
    /// Go: `type X interface { .. }`.
    Interface = 15,
    /// Go: `var`.
    Var = 16,
    /// Go: `func (r T) Name()`.
    Method = 17,
    /// Go: a method of an interface.
    IfaceMethod = 18,
    /// Go: `type X Y` (a defined type that is not a struct or interface).
    TypeDef = 19,
    /// Rust: `extern crate x as y;`.
    ExternCrate = 20,
}

impl Kind {
    pub fn from_u8(b: u8) -> Option<Kind> {
        Some(match b {
            1 => Kind::Mod,
            2 => Kind::Fn,
            3 => Kind::Struct,
            4 => Kind::Enum,
            5 => Kind::Union,
            6 => Kind::Trait,
            7 => Kind::Impl,
            8 => Kind::TypeAlias,
            9 => Kind::Const,
            10 => Kind::Static,
            11 => Kind::Macro,
            12 => Kind::Field,
            13 => Kind::Variant,
            14 => Kind::Package,
            15 => Kind::Interface,
            16 => Kind::Var,
            17 => Kind::Method,
            18 => Kind::IfaceMethod,
            19 => Kind::TypeDef,
            20 => Kind::ExternCrate,
            _ => return None,
        })
    }

    /// True for the kinds that name a type (what `Foo::` and a receiver can be).
    pub fn is_type(self) -> bool {
        matches!(
            self,
            Kind::Struct | Kind::Enum | Kind::Union | Kind::Trait | Kind::TypeAlias | Kind::Interface | Kind::TypeDef
        )
    }
}

/// No parent: the item sits at the top of the file.
pub const NO_PARENT: u32 = u32::MAX;

pub const VIS_PRIVATE: u8 = 0;
pub const VIS_PUB: u8 = 1;
pub const VIS_CRATE: u8 = 2;
pub const VIS_SUPER: u8 = 3;
/// `pub(in path)` and `pub(self)`.
pub const VIS_RESTRICTED: u8 = 4;

pub const F_HAS_BODY: u16 = 1;
/// The item, or an item it sits in, is `#[cfg(test)]`.
pub const F_CFG_TEST: u16 = 1 << 1;
/// The item sits in a function body (it cannot be named from outside).
pub const F_IN_BODY: u16 = 1 << 2;
pub const F_UNSAFE: u16 = 1 << 3;
pub const F_ASYNC: u16 = 1 << 4;
pub const F_CONST: u16 = 1 << 5;
pub const F_EXTERN: u16 = 1 << 6;
pub const F_DEPRECATED: u16 = 1 << 7;
/// An `impl Trait for Type` (the item is an impl).
pub const F_TRAIT_IMPL: u16 = 1 << 8;
/// `mod x;` with `#[path = ".."]` (the path text is `extra`).
pub const F_PATH_ATTR: u16 = 1 << 9;
pub const F_HAS_DERIVE: u16 = 1 << 10;
/// A function with a `self` parameter (Rust), or a Go method.
pub const F_HAS_SELF: u16 = 1 << 11;
/// A Go struct field without a name (an embedded type).
pub const F_EMBEDDED: u16 = 1 << 12;
/// The group of the item was never closed (half-typed code); it ends where the scanner gave up.
pub const F_UNCLOSED: u16 = 1 << 13;
pub const F_MACRO_EXPORT: u16 = 1 << 14;
/// `#[test]` (Rust) or `func TestX(t *testing.T)` (Go).
pub const F_TEST_FN: u16 = 1 << 15;

/// One item of a file. 56 bytes. Offsets are bytes into the file text. `name`, `extra` and
/// `extra2` are ids in the string table of the file scan or the root.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Item {
    pub kind: Kind,
    pub vis: u8,
    pub flags: u16,
    pub name_len: u16,
    /// The byte column of the name on its line.
    pub name_col: u16,
    pub name: u32,
    /// The index of the item this one sits in (`NO_PARENT` at the top).
    pub parent: u32,
    /// The first byte of the item (its visibility or keyword), after attributes and docs.
    pub start: u32,
    /// The byte after the last token of the item (the closing brace or the semicolon).
    pub end: u32,
    pub name_start: u32,
    /// The end of the signature: the byte before the body `{` or the `;`.
    pub sig_end: u32,
    /// The 0-based line of `start`.
    pub line: u32,
    /// The 0-based line of the last byte of the item.
    pub line_end: u32,
    /// The doc comment block (the tokens, byte range); both 0 without docs.
    pub doc_start: u32,
    pub doc_end: u32,
    /// By kind. Impl: the base name of the self type. Mod: the `#[path]` text. Method: the receiver
    /// type. Field, Const, Static, Var: the base name of the type. Fn: the base name of the result.
    pub extra: u32,
    /// By kind. Impl: the base name of the trait. Struct, Enum, Union: the derive list, "A,B".
    pub extra2: u32,
}

impl Item {
    pub fn has(&self, flag: u16) -> bool {
        self.flags & flag != 0
    }
}

/// One leaf of a `use` tree (Rust) or one import (Go).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UseRec {
    /// Rust: the full path "a::b::c" (for a glob the path of the module). Go: the import path.
    pub path: u32,
    /// The name the import binds (0 for a glob, a dot import and a blank import).
    pub alias: u32,
    /// The index of the item the `use` sits in (a mod or a fn), `NO_PARENT` at the top.
    pub parent: u32,
    pub start: u32,
    pub end: u32,
    pub line: u32,
    pub flags: u16,
    pub vis: u8,
}

pub const U_GLOB: u16 = 1;
/// Go: `import . "x"`.
pub const U_DOT: u16 = 2;
/// Go: `import _ "x"`; Rust: `use x as _;`.
pub const U_BLANK: u16 = 4;
/// The `use` is `#[cfg(test)]`.
pub const U_CFG_TEST: u16 = 8;
/// Go: the import has an explicit name.
pub const U_NAMED: u16 = 16;

/// What the limits cut, per file. Each is a bit of `FileScan::notes`.
pub const N_LONG_LINES: u32 = 1;
pub const N_ITEMS_CAPPED: u32 = 2;
pub const N_DEPTH_CAPPED: u32 = 4;
pub const N_TOKENS_CAPPED: u32 = 8;
pub const N_UNBALANCED: u32 = 16;
pub const N_LOSSY_UTF8: u32 = 32;
pub const N_UNTERMINATED: u32 = 64;
pub const N_USE_CAPPED: u32 = 128;

/// The result of scanning one file. The names are in `strings`, a table of this file alone; the
/// index moves them into the table of the root.
#[derive(Clone, Debug)]
pub struct FileScan {
    pub lang: Lang,
    pub items: Vec<Item>,
    pub uses: Vec<UseRec>,
    pub strings: Interner,
    pub lines: u32,
    pub bytes: u32,
    pub notes: u32,
    /// Go: the package name (an id in `strings`). Rust: 0.
    pub package: u32,
    /// The inner doc comment of the file (`//!`), the byte range; both 0 without one.
    pub file_doc_start: u32,
    pub file_doc_end: u32,
    /// The filter of the identifiers of the file (`bloom`); empty when the file has none.
    pub bloom: Vec<u64>,
}

impl FileScan {
    pub fn new(lang: Lang) -> FileScan {
        FileScan {
            lang,
            items: Vec::new(),
            uses: Vec::new(),
            strings: Interner::new(),
            lines: 0,
            bytes: 0,
            notes: 0,
            package: 0,
            file_doc_start: 0,
            file_doc_end: 0,
            bloom: Vec::new(),
        }
    }

    /// The name of item `i` as text.
    pub fn name(&self, i: usize) -> String {
        self.strings.text(self.items[i].name)
    }
}
