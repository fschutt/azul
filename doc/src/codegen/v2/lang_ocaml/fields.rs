//! Field accessors of the per-class modules: `get_<field>` / `set_<field>`
//! / `update_<field>` (see `raw_field_access` for the contract).
//!
//! - `get_<field> x`: an independent value - a primitive or plain data
//!   copied out, a string decoded (the field is not consumed), a heap-owning
//!   value deep-copied through `Az<T>_clone` (a record comes back armed
//!   with its finaliser);
//! - `set_<field> x v`: releases the old value with `Az<T>_delete`, then
//!   moves `v` in - a record argument is consumed (`disposed <- true`, so
//!   its finaliser never frees the bytes the field now owns);
//! - `update_<field> x f`: nested writes. `Ctypes.getf` copies, so
//!   `set_title (get_window_state opts)` would change a copy; instead `f`
//!   receives a working copy of the field, edits it with the setters, and
//!   the copy is written back when `f` returns (or raises):
//!
//!   ```ocaml
//!   Azul.WindowCreateOptions.update_window_state opts (fun ws ->
//!     Azul.FullWindowState.set_title ws "Hello";
//!     Azul.FullWindowState.update_size ws (fun sz ->
//!       Azul.WindowSize.set_dimensions sz (Azul.LogicalSize.create 400.0 300.0)))
//!   ```
//!
//!   The working copy belongs to the field: `f` must not move it into a
//!   C call or keep it.
//!
//! An api.json method of the same name wins; the accessor is then spelled
//! `<verb>_<field>_field`.
//!
//! A record that owns heap memory, has no constructor of its own and exposes every field
//! (`ListViewRow`) also gets a memberwise `create ~cells ~height`, built by [`record_create`].

use std::collections::BTreeSet;

use super::{
    super::{
        config::CodegenConfig,
        field_access::owning_record_fields,
        ir::{CodegenIR, FunctionDef, FunctionKind, StructDef},
        raw_field_access::{accessible_fields, RawField, RawFieldKind},
    },
    functions::{ocaml_binding_name, should_emit_function},
    map_type_to_ocaml_typ, ocaml_ffi_type_name, ocaml_module_name, ocaml_wrapper_type_name,
    sanitize_identifier, to_snake_case, unit_enum_module,
};

/// One accessor: its `.mli` signature and its implementation lines (a
/// leading `>` marks a body line, one level deeper than the header).
pub(super) struct Accessor {
    pub sig: String,
    pub body: Vec<String>,
}

/// The field accessors of class `s`, in field order. `taken` holds the
/// names the module already defines; the chosen names are added to it.
pub(super) fn field_accessors(
    s: &StructDef,
    ir: &CodegenIR,
    config: &CodegenConfig,
    records: &BTreeSet<&str>,
    has_wrapper: bool,
    taken: &mut BTreeSet<String>,
) -> Vec<Accessor> {
    let emitted = |f: &FunctionDef| should_emit_function(f, ir, config);
    let recv = if has_wrapper { "self.raw" } else { "self" };
    let ffi = ocaml_ffi_type_name(&s.name);
    let mut out = Vec::new();

    for f in accessible_fields(s, ir, config, &emitted) {
        let t = f.def.type_name.trim();
        let snake = to_snake_case(&f.def.name);
        let acc = format!("{}_field_{}", ffi, sanitize_identifier(&snake));
        let fp = format!("Ctypes.(addr {} |-> {})", recv, acc);
        let mut pick = |verb: &str| -> Option<String> {
            let plain = format!("{}_{}", verb, snake);
            let name = if taken.contains(&plain) {
                format!("{}_field", plain)
            } else {
                plain
            };
            taken.insert(name.clone()).then_some(name)
        };

        // An Option field reads and writes an OCaml `option`.
        if let Some(o) = super::wrappers::oc_option(t, ir, records) {
            let clone = ir.functions_for_class(t)
                .find(|g| g.kind == FunctionKind::DeepCopy)
                .map(|g| ocaml_binding_name(&g.c_name));
            let copy = match (&o.delete, clone) {
                (None, _) => Some(format!("Ctypes.getf {} {}", recv, acc)),
                (Some(_), Some(c)) => Some(format!("{} {}", c, fp)),
                (Some(_), None) => None,
            };
            let ty = format!("{} option", o.user_type());
            if let Some(read) = copy.as_deref().and_then(|c| o.of_ffi(c)) {
                if let Some(g) = pick("get") {
                    out.push(Accessor {
                        sig: format!("val {} : t -> {}", g, ty),
                        body: vec![format!("let {} (self : t) : {} =", g, ty), format!(">{}", read)],
                    });
                }
            }
            if let Some(n) = pick("set") {
                let mut body = vec![
                    format!("let {} (self : t) (v : {}) : unit =", n, ty),
                    format!(">let __new = {} in", o.to_ffi("v")),
                    format!(">let __fp = {} in", fp),
                ];
                if let Some(d) = &o.delete {
                    body.push(format!(">{} __fp;", d));
                }
                body.push(">Ctypes.(__fp <-@ __new)".to_string());
                out.push(Accessor {
                    sig: format!("val {} : t -> {} -> unit", n, ty),
                    body,
                });
            }
            continue;
        }
        match &f.kind {
            RawFieldKind::Prim { .. } => {
                let ty = map_type_to_ocaml_typ(t, ir);
                if let Some(g) = pick("get") {
                    out.push(Accessor {
                        sig: format!("val {} : t -> {}", g, ty),
                        body: vec![
                            format!("let {} (self : t) : {} =", g, ty),
                            format!(">Ctypes.getf {} {}", recv, acc),
                        ],
                    });
                }
                if let Some(n) = pick("set") {
                    out.push(Accessor {
                        sig: format!("val {} : t -> {} -> unit", n, ty),
                        body: vec![
                            format!("let {} (self : t) (v : {}) : unit =", n, ty),
                            format!(">Ctypes.setf {} {} v", recv, acc),
                        ],
                    });
                }
            }
            RawFieldKind::Pod => {
                if let Some(m) = unit_enum_module(t, ir) {
                    let ty = format!("{}.t", m);
                    if let Some(g) = pick("get") {
                        out.push(Accessor {
                            sig: format!("val {} : t -> {}", g, ty),
                            body: vec![
                                format!("let {} (self : t) : {} =", g, ty),
                                format!(
                                    ">match {}.of_int (Ctypes.getf {} {}) with Some __v -> __v | None -> invalid_arg \"{}\"",
                                    m, recv, acc, g
                                ),
                            ],
                        });
                    }
                    if let Some(n) = pick("set") {
                        out.push(Accessor {
                            sig: format!("val {} : t -> {} -> unit", n, ty),
                            body: vec![
                                format!("let {} (self : t) (v : {}) : unit =", n, ty),
                                format!(">Ctypes.setf {} {} ({}.to_int v)", recv, acc, m),
                            ],
                        });
                    }
                    continue;
                }
                let ty = map_type_to_ocaml_typ(t, ir);
                if !ty.ends_with("Ctypes.structure") {
                    continue;
                }
                if let Some(g) = pick("get") {
                    out.push(Accessor {
                        sig: format!("val {} : t -> {}", g, ty),
                        body: vec![
                            format!("let {} (self : t) : {} =", g, ty),
                            format!(">Ctypes.getf {} {}", recv, acc),
                        ],
                    });
                }
                if let Some(n) = pick("set") {
                    out.push(Accessor {
                        sig: format!("val {} : t -> {} -> unit", n, ty),
                        body: vec![
                            format!("let {} (self : t) (v : {}) : unit =", n, ty),
                            format!(">Ctypes.setf {} {} v", recv, acc),
                        ],
                    });
                }
                if let Some(u) = pick("update") {
                    out.push(Accessor {
                        sig: format!("val {} : t -> ({} -> unit) -> unit", u, ty),
                        body: vec![
                            format!("let {} (self : t) (f : {} -> unit) : unit =", u, ty),
                            format!(">let __fp = {} in", fp),
                            ">let __v = Ctypes.(!@ __fp) in".to_string(),
                            ">Fun.protect ~finally:(fun () -> Ctypes.(__fp <-@ __v)) (fun () -> f __v)"
                                .to_string(),
                        ],
                    });
                }
            }
            RawFieldKind::Str { delete } => {
                let delete = ocaml_binding_name(delete);
                if let Some(g) = pick("get") {
                    out.push(Accessor {
                        sig: format!("val {} : t -> string", g),
                        body: vec![
                            format!("let {} (self : t) : string =", g),
                            format!(">azul_string_of_az (Ctypes.getf {} {})", recv, acc),
                        ],
                    });
                }
                if let Some(n) = pick("set") {
                    out.push(Accessor {
                        sig: format!("val {} : t -> string -> unit", n),
                        body: vec![
                            format!("let {} (self : t) (v : string) : unit =", n),
                            ">let __new = azul_az_string v in".to_string(),
                            format!(">let __fp = {} in", fp),
                            format!(">{} __fp;", delete),
                            ">Ctypes.(__fp <-@ __new)".to_string(),
                        ],
                    });
                }
            }
            RawFieldKind::Heap { delete, clone } => {
                let delete = ocaml_binding_name(delete);
                let clone = clone.as_deref().map(ocaml_binding_name);
                if records.contains(t) {
                    let r = ocaml_wrapper_type_name(t);
                    if let Some(clone) = &clone {
                        if let Some(g) = pick("get") {
                            out.push(Accessor {
                                sig: format!("val {} : t -> {}", g, r),
                                body: vec![
                                    format!("let {} (self : t) : {} =", g, r),
                                    format!(">make_{} ({} {})", r, clone, fp),
                                ],
                            });
                        }
                    }
                    if let Some(n) = pick("set") {
                        out.push(Accessor {
                            sig: format!("val {} : t -> {} -> unit", n, r),
                            body: vec![
                                format!("let {} (self : t) (v : {}) : unit =", n, r),
                                format!(
                                    ">if v.disposed then invalid_arg \"{}: the value was already consumed\";",
                                    n
                                ),
                                format!(">let __fp = {} in", fp),
                                format!(">{} __fp;", delete),
                                ">Ctypes.(__fp <-@ v.raw);".to_string(),
                                ">v.disposed <- true".to_string(),
                            ],
                        });
                    }
                    if let Some(u) = pick("update") {
                        out.push(Accessor {
                            sig: format!("val {} : t -> ({} -> unit) -> unit", u, r),
                            body: vec![
                                format!("let {} (self : t) (f : {} -> unit) : unit =", u, r),
                                format!(">let __fp = {} in", fp),
                                // A working copy that owns nothing: no
                                // finaliser, and `disposed` so no consuming
                                // call frees it either.
                                format!(
                                    ">let (__v : {}) = {{ raw = Ctypes.(!@ __fp); disposed = true }} in",
                                    r
                                ),
                                ">Fun.protect ~finally:(fun () -> Ctypes.(__fp <-@ __v.raw)) (fun () -> f __v)"
                                    .to_string(),
                            ],
                        });
                    }
                    continue;
                }
                let ty = map_type_to_ocaml_typ(t, ir);
                if !ty.ends_with("Ctypes.structure") {
                    continue;
                }
                if let Some(clone) = &clone {
                    if let Some(g) = pick("get") {
                        out.push(Accessor {
                            sig: format!("val {} : t -> {}", g, ty),
                            body: vec![
                                format!("let {} (self : t) : {} =", g, ty),
                                format!(">{} {}", clone, fp),
                            ],
                        });
                    }
                }
                if let Some(n) = pick("set") {
                    out.push(Accessor {
                        sig: format!("val {} : t -> {} -> unit", n, ty),
                        body: vec![
                            format!("let {} (self : t) (v : {}) : unit =", n, ty),
                            format!(">let __fp = {} in", fp),
                            format!(">{} __fp;", delete),
                            ">Ctypes.(__fp <-@ v)".to_string(),
                        ],
                    });
                }
            }
        }
    }
    out
}

/// What one field contributes to a memberwise `create`: the OCaml type of the labelled parameter,
/// the expression that moves its value into the new struct, and whether the value is a wrapper
/// record the new struct takes over (so it is checked first and marked consumed after).
struct FieldValue {
    ty: String,
    value: String,
    takes_record: bool,
}

fn field_value(
    f: &RawField,
    ir: &CodegenIR,
    records: &BTreeSet<&str>,
    id: &str,
) -> Option<FieldValue> {
    let t = f.def.type_name.trim();
    let plain = |ty: String, value: String| FieldValue {
        ty,
        value,
        takes_record: false,
    };
    let structure = |ty: String| ty.ends_with("Ctypes.structure").then_some(ty);
    if let Some(o) = super::wrappers::oc_option(t, ir, records) {
        return Some(plain(format!("{} option", o.user_type()), o.to_ffi(id)));
    }
    match &f.kind {
        RawFieldKind::Prim { .. } => Some(plain(map_type_to_ocaml_typ(t, ir), id.to_string())),
        RawFieldKind::Pod => match unit_enum_module(t, ir) {
            Some(m) => Some(plain(format!("{}.t", m), format!("({}.to_int {})", m, id))),
            None => structure(map_type_to_ocaml_typ(t, ir)).map(|ty| plain(ty, id.to_string())),
        },
        RawFieldKind::Str { .. } => Some(plain(
            "string".to_string(),
            format!("(azul_az_string {})", id),
        )),
        RawFieldKind::Heap { .. } if records.contains(t) => Some(FieldValue {
            ty: ocaml_wrapper_type_name(t),
            value: format!("{}.raw", id),
            takes_record: true,
        }),
        RawFieldKind::Heap { .. } => {
            structure(map_type_to_ocaml_typ(t, ir)).map(|ty| plain(ty, id.to_string()))
        }
    }
}

/// The memberwise `create ~<field> ...` of a record that owns heap memory and is only its fields
/// (see [`owning_record_fields`]): a fresh struct, every field written in declaration order, the
/// wrapper records it was given marked consumed so that their finalisers never free what the new
/// value now owns. A record is checked before anything is written, so a value that was consumed
/// already raises `Invalid_argument` and leaves the others untouched. `None` for any other class,
/// and for a class whose smart constructor already is `create`.
pub(super) fn record_create(
    s: &StructDef,
    ir: &CodegenIR,
    config: &CodegenConfig,
    records: &BTreeSet<&str>,
) -> Option<Accessor> {
    if !records.contains(s.name.as_str()) {
        return None;
    }
    owning_record_fields(s, ir, config)?;
    let emitted = |f: &FunctionDef| should_emit_function(f, ir, config);
    let fields = accessible_fields(s, ir, config, &emitted);
    if fields.len() != s.fields.len() {
        return None;
    }
    let ffi = ocaml_ffi_type_name(&s.name);
    let module = ocaml_module_name(&s.name);
    let mut labels = Vec::new();
    let mut params = Vec::new();
    let mut checks = Vec::new();
    let mut stores = Vec::new();
    for f in &fields {
        let id = sanitize_identifier(&to_snake_case(&f.def.name));
        let v = field_value(f, ir, records, &id)?;
        labels.push(format!("{}:{}", id, v.ty));
        params.push(format!("~({} : {})", id, v.ty));
        stores.push(format!(
            ">Ctypes.setf __r {}_field_{} {};",
            ffi, id, v.value
        ));
        if v.takes_record {
            checks.push(format!(
                ">if {}.disposed then invalid_arg \"{}.create: {} was already consumed\";",
                id, module, id
            ));
            stores.push(format!(">{}.disposed <- true;", id));
        }
    }
    let mut body = vec![format!("let create {} : t =", params.join(" "))];
    body.extend(checks);
    body.push(format!(">let __r = Ctypes.make {} in", ffi));
    body.extend(stores);
    body.push(format!(">make_{} __r", ocaml_wrapper_type_name(&s.name)));
    Some(Accessor {
        sig: format!("val create : {} -> t", labels.join(" -> ")),
        body,
    })
}
