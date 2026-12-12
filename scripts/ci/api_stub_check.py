#!/usr/bin/env python3
"""api_stub_check.py: type-check azul-appkit and the app crates against a STUB of the azul API, in minutes instead of the full gate's hour.

The slow part of every gate of an app is building libazul. A compile error in an app (a wrong argument count, a method the widget does not have, a type that is not
the one api.json says) costs that hour each time it is found, and the apps are written without a compiler at hand. This tool takes the engine out of the loop:

  1. it generates a crate named `azul-dll` (lib name `azul`) from api.json: every class the checked crates (and the path crates they use) name, with its fields,
     variants, derives, constructors and functions as SIGNATURES with `unimplemented!()` bodies, in the conventions of the Rust binding generator
     (doc/src/codegen/v2/lang_rust.rs: an owned argument is `impl Into<T>`, a callback wrapper argument takes the raw fn-pointer typedef, `self` as the api says);
     every other class the signatures mention is an opaque unit struct;
  2. on a CI runner it puts that crate in the place of `dll/` of the checkout (the manifest names every feature any manifest of the workspace asks of azul-dll);
  3. `cargo check --lib --tests` and `cargo clippy --all-targets --no-deps -- -D warnings` (the gate's own commands) run for every package named on the command line:
     the REAL appkit, storage, pim and the apps, against the stub. Nothing links, nothing of the engine is built.

    scripts/remote.sh run <full sha> ubuntu-22.04 'bash scripts/ci/api_stub_check.sh azlin-appkit azlin-notes azlin-contacts azlin-tasks'
    python3 scripts/ci/api_stub_check.py gen <out dir> azul-appkit AzNotes     # the stub crate alone, to read (no build, no swap)

A package is `name` or `name:feature,feature` (`azlin-appkit` means `azlin-appkit:azul`); `--no-clippy PACKAGE` checks a package without linting it (a crate with lints of its
own that are not this work's). Every enum variant has its function and every Default its `create_default`, as the generated bindings have them. What this proves: the names, the arity, the types and the lints of the code as
api.json describes the engine. What it does not: the engine's behaviour, hand-written parts of the real bindings that api.json does not list (a gap of the stub shows as an
error that names an item api.json has: add it to EXTRA_RS), and a platform the runner is not (`--target` checks one more).

The checkout is changed (dll/Cargo.toml, dll/src/lib.rs, Cargo.lock): on a CI runner only (GITHUB_ACTIONS=true), or with --in-place.

RUNS ON A RUNNER; NEVER ON THE 8 GB MAC. The stub is 25 to 28 thousand lines: a parse check of it alone (`rustfmt --check`) peaked at 8.8 GB of memory, and cargo,
rustc or clippy on it or on any file generated like it is the kernel-panic class of that machine. `gen` is python only and safe anywhere; nothing that compiles, checks or
formats the crate it writes is.
"""
import argparse
import os
import re
import subprocess
import sys
import time
from pathlib import Path

try:  # Python 3.11 and later; the runner's 3.10 has the backport
    import tomllib
except ImportError:  # pragma: no cover
    import tomli as tomllib

ROOT = Path(__file__).resolve().parents[2]

# ---- the stub: signatures generated from api.json ------------------------------------------------------------------------------------------
# (the generator of the AzContacts helper of WP-B, 2026-12-02, made a tool: only the classes the sources use are full; every other type the signatures
# name is an opaque unit struct)

classes = {}
module_of = {}


def load_api(api):
    """`api` is api.json's `api` object: {module: {"classes": {name: class}}}."""
    classes.clear()
    module_of.clear()
    for mod, m in api.items():
        for cn, c in m['classes'].items():
            classes[cn] = c
            module_of[cn] = mod
    expand_aliases()


def expand_aliases():
    """A class that is an alias (`PhysicalPositionI32 = PhysicalPosition<i32>`, `StyleCursorValue = CssPropertyValue<StyleCursor>`, `ScanCode = u32`) gets the
    fields or variants of what it names, the generic parameters replaced by its arguments (the real bindings write each alias out as a type of its own); an alias
    of a primitive or of something api.json does not describe becomes a `type`."""
    for name, c in list(classes.items()):
        alias = c.get('type_alias')
        if not alias:
            continue
        target = alias.get('target', '')
        pointer = {'constptr': '*const ', 'mutptr': '*mut '}.get(alias.get('ref_kind'), '')
        if target not in classes or target == name:
            if target:
                classes[name] = dict(c, prim_alias=pointer + target)
            continue
        t = classes[target]
        mapping = dict(zip(t.get('generic_params') or [], alias.get('generic_args') or []))

        def subst(text):
            return re.sub(r'[A-Za-z_][A-Za-z0-9_]*', lambda m: mapping.get(m.group(0), m.group(0)), text)

        new = dict(c)
        for key in ('struct_fields', 'enum_fields'):
            if key in t and key not in c:
                rows = []
                for fd in t[key]:
                    row = {}
                    for k, v in fd.items():
                        row[k] = dict(v, type=subst(v['type'])) if isinstance(v, dict) and 'type' in v else v
                    rows.append(row)
                new[key] = rows
        # what the alias lists itself, then what the generic has - and Copy of the generic only when its arguments are Copy too
        args = alias.get('generic_args') or []

        def copy_of(arg):
            ac = classes.get(arg, {})
            return arg in PRIMS or 'Copy' in (ac.get('derive') or []) + (ac.get('custom_impls') or [])

        # an alias is Copy only when every argument is (`LayoutHeightValue` lists Copy and `LayoutHeight` is not: the type could not be Copy)
        copyable = all(copy_of(a) for a in args)
        for key in ('derive', 'custom_impls'):
            kept = [trait for trait in (c.get(key) or []) if trait != 'Copy' or copyable]
            for trait in t.get(key) or []:
                if trait not in kept and (trait != 'Copy' or copyable):
                    kept.append(trait)
            if kept:
                new[key] = kept
        if 'repr' in t and 'repr' not in c:
            new['repr'] = t['repr']
        classes[name] = new


def field_names(c):
    """The classes the fields of a struct and the payloads of an enum name: a value of the class has them to read and to write."""
    out = set()
    for fd in c.get('struct_fields', []):
        for k, v in fd.items():
            out.add(re.sub(r'^\*(const|mut) ', '', v['type'].strip()))
    for fd in c.get('enum_fields', []):
        for k, v in fd.items():
            if v and 'type' in v:
                out.add(re.sub(r'^\*(const|mut) ', '', v['type'].strip()))
    return {n for n in out if n in classes and n not in PRIMS}


def ident_set(paths):
    """Every identifier that appears in the Rust files under `paths` (files, or folders searched below)."""
    words = set()
    files = []
    for p in paths:
        p = str(p)
        if os.path.isdir(p):
            for base, dirs, names in os.walk(p):
                dirs[:] = [d for d in dirs if d not in ('target', '.git')]
                files += [os.path.join(base, n) for n in names if n.endswith('.rs')]
        elif p.endswith('.rs'):
            files.append(p)
    for f in files:
        with open(f, encoding='utf-8', errors='replace') as fh:
            words |= set(re.findall(r'[A-Za-z_][A-Za-z0-9_]*', fh.read()))
    return words


PRIMS = {'bool', 'f32', 'f64', 'u8', 'u16', 'u32', 'u64', 'usize', 'i8', 'i16', 'i32', 'i64', 'isize', 'c_void', 'c_int', 'c_char'}

PRELUDE = ['App', 'AppConfig', 'Dom', 'NodeData', 'DomVec', 'NodeType', 'On', 'Callback', 'LayoutCallback', 'LayoutCallbackInfo',
           'CallbackInfo', 'VirtualViewCallback', 'VirtualViewCallbackInfo', 'VirtualViewReturn', 'WriteBackCallback', 'TimerCallback',
           'TimerCallbackInfo', 'TimerCallbackReturn', 'RefAny', 'Update', 'Css', 'CssProperty', 'ColorU', 'StyledDom', 'EventFilter',
           'HoverEventFilter', 'FocusEventFilter', 'WindowEventFilter', 'ApplicationEventFilter', 'ComponentEventFilter',
           'ExternalEventFilter', 'LogicalSize', 'LogicalPosition', 'LayoutSize', 'LayoutPoint', 'LogicalRect', 'LayoutRect',
           'OptionStyledDom', 'OptionLogicalPosition', 'OptionRefAny', 'OptionDom', 'OptionString', 'ResultXmlXmlError',
           'ResultUrlUrlParseError', 'Xml', 'XmlError', 'WindowCreateOptions', 'WindowState', 'Button', 'Label', 'TextInput',
           'CheckBox', 'NumberInput', 'ProgressBar', 'ColorInput', 'FileInput', 'Thread', 'ThreadId', 'ThreadSender',
           'ThreadReceiver', 'ThreadSendMsg', 'ThreadReceiveMsg', 'ThreadWriteBackMsg', 'TimerId', 'Timer', 'Duration', 'Instant']

HAND = {'String', 'RefAny'}  # written by hand in the prelude below


def az(n):
    return 'Az' + n


def rust_type(t):
    """api.json type text -> Rust type text inside the stub's ffi module."""
    t = t.strip()
    m = re.match(r'^\*(const|mut) (.+)$', t)
    if m:
        inner = rust_type(m.group(2))
        return '*%s %s' % (m.group(1), inner)
    if t in PRIMS:
        return {'c_void': 'core::ffi::c_void', 'c_int': 'i32', 'c_char': 'i8'}.get(t, t)
    if t in classes:
        return az(t)
    return az(t)  # unknown: becomes an opaque stub


def field_type(v):
    """A field's Rust type: its api type with the pointer kind it carries."""
    t = rust_type(v['type'])
    rk = v.get('ref_kind')
    if rk == 'constptr':
        return '*const ' + t
    if rk == 'mutptr':
        return '*mut ' + t
    return t


VEC_FUNCS = {'create'}


def collect_names(c, vec=False):
    """Every class name a class definition mentions (a Vec wrapper: its element only)."""
    out = set()
    if vec:
        return out
    for fd in c.get('struct_fields', []):
        for k, v in fd.items():
            out.add(v['type'])
    for fd in c.get('enum_fields', []):
        for k, v in fd.items():
            if v and 'type' in v:
                out.add(v['type'])
    for kind in ('constructors', 'functions'):
        for fn, f in (c.get(kind) or {}).items():
            for a in f.get('fn_args', []):
                for k, v in a.items():
                    if k != 'self':
                        out.add(v)
            r = f.get('returns')
            if isinstance(r, dict):
                out.add(r['type'])
    cd = c.get('callback_typedef')
    if cd:
        for a in cd.get('fn_args', []):
            out.add(a['type'])
        r = cd.get('returns')
        if r:
            out.add(r['type'])
    clean = set()
    for n in out:
        n = n.strip()
        m = re.match(r'^\*(const|mut) (.+)$', n)
        if m:
            n = m.group(2).strip()
        if n not in PRIMS:
            clean.add(n)
    return clean


def derives(c):
    keep = {'Debug', 'Clone', 'Copy', 'PartialEq', 'Eq', 'PartialOrd', 'Ord', 'Hash', 'Default'}
    got = [d for d in c.get('derive', []) if d in keep] + [d for d in c.get('custom_impls', []) if d in keep]
    out = []
    for d in got:
        if d not in out:
            out.append(d)
    return out


def impls(n, traits):
    """Manual trait impls (no derive recursion into field types): bodies that never run; Send and Sync as the real bindings have them (their
    pointers are the library's, and values move between threads on purpose)."""
    out = ['unsafe impl Send for %s {}' % n, 'unsafe impl Sync for %s {}' % n]
    for t in traits:
        if t == 'Debug':
            out.append('impl core::fmt::Debug for %s { fn fmt(&self, f: &mut core::fmt::Formatter<\'_>) -> core::fmt::Result { f.write_str("%s") } }' % (n, n))
        elif t == 'Clone':
            out.append('impl Clone for %s { fn clone(&self) -> Self { unimplemented!() } }' % n)
        elif t == 'Copy':
            out.append('impl Copy for %s {}' % n)
        elif t == 'PartialEq':
            out.append('impl PartialEq for %s { fn eq(&self, _: &Self) -> bool { true } }' % n)
        elif t == 'Eq':
            out.append('impl Eq for %s {}' % n)
        elif t == 'PartialOrd':
            out.append('impl PartialOrd for %s { fn partial_cmp(&self, _: &Self) -> Option<core::cmp::Ordering> { Some(core::cmp::Ordering::Equal) } }' % n)
        elif t == 'Ord':
            out.append('impl Ord for %s { fn cmp(&self, _: &Self) -> core::cmp::Ordering { core::cmp::Ordering::Equal } }' % n)
        elif t == 'Hash':
            out.append('impl core::hash::Hash for %s { fn hash<H: core::hash::Hasher>(&self, _: &mut H) {} }' % n)
        elif t == 'Default':
            out.append('impl Default for %s { fn default() -> Self { unimplemented!() } }' % n)
    return '\n'.join(out)


def callback_typedef_name(type_name):
    """The raw fn-pointer typedef a callback-wrapper argument takes, or None: a managed callback is a typedef whose first
    argument is the RefAny (a GetSystemTimeCallback, a `fn() -> Instant`, is a plain struct argument)."""
    if type_name.endswith('Callback') and (type_name + 'Type') in classes and 'callback_typedef' in classes[type_name + 'Type']:
        cd = classes[type_name + 'Type']['callback_typedef']
        first = (cd.get('fn_args') or [{}])[0].get('type') if cd.get('fn_args') else None
        if first == 'RefAny':
            return type_name + 'Type'
    return None


def is_callback_type(type_name):
    return 'callback_typedef' in classes.get(type_name, {}) or callback_typedef_name(type_name) is not None or type_name.endswith('Callback')


def emit_fn(fname, f, kind, lines, taken, owner=None):
    if fname in taken:
        return
    taken.add(fname)
    args = f.get('fn_args', [])
    self_arg = None
    params = []
    generics = []
    gi = 0
    for a in args:
        (k, v), = a.items()
        if k == 'self':
            self_arg = {'ref': '&self', 'refmut': '&mut self', 'value': 'self'}.get(v, '&self')
            continue
        cb = callback_typedef_name(v)
        if cb:
            params.append('%s: %s' % (rn(k), az(cb)))
            continue
        is_ref = v.endswith('Ref') or v.endswith('RefMut')
        if v not in PRIMS and not is_callback_type(v) and not is_ref and not v.startswith('*'):
            generics.append('I%d: Into<%s>' % (gi, rust_type(v)))
            params.append('%s: I%d' % (rn(k), gi))
            gi += 1
        else:
            params.append('%s: %s' % (rn(k), rust_type(v)))
    if self_arg:
        params.insert(0, self_arg)
    r = f.get('returns')
    ret = (' -> ' + rust_type(r['type'])) if isinstance(r, dict) else ((' -> ' + az(owner)) if (kind == 'constructors' and owner) else '')
    gen = ('<' + ', '.join(generics) + '>') if generics else ''
    lines.append('    pub fn %s%s(%s)%s { unimplemented!() }' % (rn(fname), gen, ', '.join(params), ret))


# The names the binding generator keeps for its trait functions (doc/src/codegen/v2/ir.rs `FunctionKind::c_suffix`): a variant that would take one is
# given `Variant` after it (ir_builder.rs `variant_constructor_method_name`).
RESERVED_VARIANT_NAMES = {'default', 'delete', 'clone', 'partialEq', 'partialCmp', 'cmp', 'hash', 'createDefault', 'toDbgString'}


def variant_ctor_name(variant):
    """The Rust name of the function the generator writes for an enum variant: the first letter lowered (`Variant` after a reserved name), then
    snake_case as lang_rust.rs does it (an underscore before every capital but the first letter): ContentEditable -> content_editable."""
    method = variant[:1].lower() + variant[1:]
    if method in RESERVED_VARIANT_NAMES:
        method += 'Variant'
    out = []
    for i, ch in enumerate(method):
        if ch.isupper():
            if i > 0:
                out.append('_')
            out.append(ch.lower())
        else:
            out.append(ch)
    return ''.join(out)


def variant_fns(name, c, lines, taken):
    """One function per variant of an enum, as every generated binding has them (`AttributeType::draggable(true)`, `OptionString::some(s)`,
    `Update::do_nothing()`): no argument for a unit variant, `payload` for a tuple variant; a function api.json lists under that name wins."""
    for fd in c.get('enum_fields', []):
        for k, v in fd.items():
            args = [{'payload': v['type']}] if v and 'type' in v else []
            emit_fn(variant_ctor_name(k), {'fn_args': args, 'returns': {'type': name}}, 'constructors', lines, taken, name)


def trait_fns(name, traits, lines, taken):
    """The functions the generator writes for the traits of a type (`create_default` for a Default)."""
    if 'Default' in traits:
        emit_fn('create_default', {'fn_args': [], 'returns': {'type': name}}, 'constructors', lines, taken, name)


KEYWORDS = {'type', 'ref', 'mut', 'move', 'match', 'fn', 'in', 'as', 'box', 'loop', 'where', 'use', 'mod', 'impl', 'trait', 'dyn', 'self', 'super', 'crate', 'static', 'const', 'let', 'if', 'else', 'for', 'while', 'return', 'break', 'continue', 'async', 'await', 'true', 'false', 'struct', 'enum', 'pub', 'unsafe', 'extern', 'yield', 'try', 'macro', 'priv', 'abstract', 'become', 'do', 'final', 'override', 'typeof', 'unsized', 'virtual'}


def rn(n):
    return 'r#' + n if n in KEYWORDS else n


def emit_class(name, full, out, option_elem, vec_elem):
    c = classes[name]
    n = az(name)
    ds = derives(c)
    ALL = ['Debug', 'Clone', 'Copy', 'PartialEq', 'Eq', 'PartialOrd', 'Ord', 'Hash', 'Default']
    if 'prim_alias' in c:
        out.append('pub type %s = %s;' % (n, rust_type(c['prim_alias'])))
        return
    if 'callback_typedef' in c:
        cd = c['callback_typedef']
        args = ', '.join(rust_type(a['type']) for a in cd.get('fn_args', []))
        r = cd.get('returns')
        ret = (' -> ' + rust_type(r['type'])) if r else ''
        out.append('pub type %s = extern "C" fn(%s)%s;' % (n, args, ret))
        return
    if not full:
        out.append('pub struct %s;\n%s' % (n, impls(n, ALL)))
        return
    if name in vec_elem:
        e = rust_type(vec_elem[name])
        out.append('pub struct %s { pub items: Vec<%s> }\n%s' % (n, e, impls(n, ds or ['Debug', 'Clone', 'Default'])))
        out.append('impl From<Vec<%s>> for %s { fn from(items: Vec<%s>) -> Self { Self { items } } }' % (e, n, e))
        out.append('impl %s {\n    pub fn from_vec(items: Vec<%s>) -> Self { Self { items } }\n    pub fn as_ref(&self) -> &[%s] { &self.items }\n    pub fn into_library_owned_vec(self) -> Vec<%s> { self.items }\n    pub fn from_item(item: %s) -> Self { Self { items: vec![item] } }\n}' % (n, e, e, e, e))
        # the rest of what the real `impl_vec!` (css/src/macros.rs) gives every vec wrapper
        out.append('impl %s {\n    pub fn new() -> Self { Self { items: Vec::new() } }\n    pub fn with_capacity(cap: usize) -> Self { Self { items: Vec::with_capacity(cap) } }\n    pub fn iter(&self) -> core::slice::Iter<\'_, %s> { self.items.iter() }\n    pub fn len(&self) -> usize { self.items.len() }\n    pub fn is_empty(&self) -> bool { self.items.is_empty() }\n    pub fn get(&self, index: usize) -> Option<&%s> { self.items.get(index) }\n    pub fn as_slice(&self) -> &[%s] { &self.items }\n}' % (n, e, e, e))
        out.append('impl AsRef<[%s]> for %s { fn as_ref(&self) -> &[%s] { &self.items } }' % (e, n, e))
        # the generated bindings give every vec wrapper a slice's methods through Deref, indexing, and a mutable slice
        out.append('impl core::ops::Deref for %s { type Target = [%s]; fn deref(&self) -> &[%s] { &self.items } }' % (n, e, e))
        out.append('impl core::ops::DerefMut for %s { fn deref_mut(&mut self) -> &mut [%s] { &mut self.items } }' % (n, e))
        out.append('impl core::ops::Index<usize> for %s { type Output = %s; fn index(&self, i: usize) -> &%s { &self.items[i] } }' % (n, e, e))
        out.append('impl core::ops::IndexMut<usize> for %s { fn index_mut(&mut self, i: usize) -> &mut %s { &mut self.items[i] } }' % (n, e))
        out.append('impl %s { pub fn as_slice_mut(&mut self) -> &mut [%s] { &mut self.items } }' % (n, e))
        out.append("impl<'a> IntoIterator for &'a mut %s { type Item = &'a mut %s; type IntoIter = core::slice::IterMut<'a, %s>; fn into_iter(self) -> Self::IntoIter { self.items.iter_mut() } }" % (n, e, e))
        out.append('impl core::iter::FromIterator<%s> for %s { fn from_iter<I: IntoIterator<Item = %s>>(iter: I) -> Self { Self { items: iter.into_iter().collect() } } }' % (e, n, e))
        out.append("impl<'a> IntoIterator for &'a %s { type Item = &'a %s; type IntoIter = core::slice::Iter<'a, %s>; fn into_iter(self) -> Self::IntoIter { self.items.iter() } }" % (n, e, e))
        taken = {'from_vec', 'as_ref', 'into_library_owned_vec', 'from_item'}
        lines = ['impl %s {' % n]
        for kind in ('constructors', 'functions'):
            for fn, f in (c.get(kind) or {}).items():
                if fn in VEC_FUNCS:
                    emit_fn(fn, f, kind, lines, taken, name)
        lines.append('}')
        if len(lines) > 2:
            out.append('\n'.join(lines))
        return
    if name in option_elem:
        e = rust_type(option_elem[name])
        out.append('pub enum %s { None, Some(%s) }\n%s' % (n, e, impls(n, ds or ['Debug', 'Clone'])))
        out.append('impl From<Option<%s>> for %s { fn from(o: Option<%s>) -> Self { match o { Some(v) => Self::Some(v), None => Self::None } } }' % (e, n, e))
        out.append('impl %s {\n    pub fn into_option(self) -> Option<%s> { match self { Self::Some(v) => Some(v), Self::None => None } }\n    pub fn as_ref(&self) -> Option<&%s> { match self { Self::Some(v) => Some(v), Self::None => None } }\n    pub fn is_some(&self) -> bool { matches!(self, Self::Some(_)) }\n    pub fn is_none(&self) -> bool { matches!(self, Self::None) }\n    pub fn to_option(&self) -> Option<%s> { unimplemented!() }\n}' % (n, e, e, e))
        lines = ['impl %s {' % n]
        taken = {'into_option', 'as_ref', 'is_some', 'is_none', 'to_option'}
        variant_fns(name, c, lines, taken)
        trait_fns(name, ds or ['Debug', 'Clone'], lines, taken)
        lines.append('}')
        if len(lines) > 2:
            out.append('\n'.join(lines))
        return
    if name.startswith('Result') and 'enum_fields' in c and len(c['enum_fields']) == 1 and set(c['enum_fields'][0].keys()) == {'Ok', 'Err'}:
        ok = rust_type(c['enum_fields'][0]['Ok']['type']) if c['enum_fields'][0]['Ok'] and 'type' in c['enum_fields'][0]['Ok'] else '()'
        er = rust_type(c['enum_fields'][0]['Err']['type'])
        out.append('pub enum %s { Ok(%s), Err(%s) }\n%s' % (n, ok, er, impls(n, ds or ['Debug', 'Clone'])))
        out.append('impl %s {\n    pub fn into_result(self) -> Result<%s, %s> { match self { Self::Ok(v) => Ok(v), Self::Err(e) => Err(e) } }\n    pub fn as_ref(&self) -> Result<&%s, &%s> { match self { Self::Ok(v) => Ok(v), Self::Err(e) => Err(e) } }\n}' % (n, ok, er, ok, er))
        lines = ['impl %s {' % n]
        taken = {'into_result', 'as_ref'}
        variant_fns(name, c, lines, taken)
        trait_fns(name, ds or ['Debug', 'Clone'], lines, taken)
        lines.append('}')
        if len(lines) > 2:
            out.append('\n'.join(lines))
        return
    if 'enum_fields' in c:
        vs = []
        for fd in c['enum_fields']:
            for k, v in fd.items():
                if v and 'type' in v:
                    vs.append('    %s(%s),' % (k, rust_type(v['type'])))
                else:
                    vs.append('    %s,' % k)
        out.append('pub enum %s {\n%s\n}\n%s' % (n, '\n'.join(vs), impls(n, ds)))
    elif 'struct_fields' in c:
        fs = []
        for fd in c['struct_fields']:
            for k, v in fd.items():
                fs.append('    pub %s: %s,' % (rn(k), field_type(v)))
        out.append('pub struct %s {\n%s\n}\n%s' % (n, '\n'.join(fs), impls(n, ds)))
    else:
        out.append('pub struct %s;\n%s' % (n, impls(n, ALL)))
    lines = ['impl %s {' % n]
    taken = set()
    for kind in ('constructors', 'functions'):
        for fn, f in (c.get(kind) or {}).items():
            emit_fn(fn, f, kind, lines, taken, name)
    if 'enum_fields' in c:
        variant_fns(name, c, lines, taken)
    trait_fns(name, ds, lines, taken)
    lines.append('}')
    if len(lines) > 2:
        out.append('\n'.join(lines))



# ---- the parts of the real bindings that api.json does not list ----------------------------------------------------------------------------

HAND_RS = r'''
    // ---- hand-written: the string, the RefAny ----
    #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
    pub struct AzString {
        s: std::borrow::Cow<'static, str>,
    }
    impl AzString {
        pub const fn from_const_str(s: &'static str) -> AzString {
            AzString { s: std::borrow::Cow::Borrowed(s) }
        }
        pub fn as_str(&self) -> &str {
            &self.s
        }
        pub fn tr(key: &str) -> AzString {
            AzString::from(key)
        }
        pub fn create() -> AzString {
            AzString::default()
        }
    }
    impl AzString {
        pub fn from_string(s: std::string::String) -> AzString {
            AzString::from(s)
        }
        pub fn into_library_owned_string(self) -> std::string::String {
            self.s.into_owned()
        }
    }
    impl core::ops::Deref for AzString {
        type Target = str;
        fn deref(&self) -> &str {
            &self.s
        }
    }
    impl AsRef<str> for AzString {
        fn as_ref(&self) -> &str {
            &self.s
        }
    }
    impl From<&str> for AzString {
        fn from(s: &str) -> AzString {
            AzString { s: std::borrow::Cow::Owned(s.to_string()) }
        }
    }
    impl From<std::string::String> for AzString {
        fn from(s: std::string::String) -> AzString {
            AzString { s: std::borrow::Cow::Owned(s) }
        }
    }
    impl From<&std::string::String> for AzString {
        fn from(s: &std::string::String) -> AzString {
            AzString { s: std::borrow::Cow::Owned(s.clone()) }
        }
    }
    impl From<AzString> for std::string::String {
        fn from(s: AzString) -> std::string::String {
            s.s.into_owned()
        }
    }
    impl core::fmt::Display for AzString {
        fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            f.write_str(&self.s)
        }
    }

    pub struct AzRefAny {
        inner: std::rc::Rc<std::cell::RefCell<Box<dyn std::any::Any>>>,
    }
    unsafe impl Send for AzRefAny {}
    unsafe impl Sync for AzRefAny {}
    impl Clone for AzRefAny {
        fn clone(&self) -> Self {
            AzRefAny { inner: self.inner.clone() }
        }
    }
    impl core::fmt::Debug for AzRefAny {
        fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            f.write_str("RefAny")
        }
    }
    impl PartialEq for AzRefAny {
        fn eq(&self, _: &Self) -> bool {
            true
        }
    }
    impl Eq for AzRefAny {}
    impl PartialOrd for AzRefAny {
        fn partial_cmp(&self, _: &Self) -> Option<core::cmp::Ordering> {
            Some(core::cmp::Ordering::Equal)
        }
    }
    impl Ord for AzRefAny {
        fn cmp(&self, _: &Self) -> core::cmp::Ordering {
            core::cmp::Ordering::Equal
        }
    }
    impl core::hash::Hash for AzRefAny {
        fn hash<H: core::hash::Hasher>(&self, _: &mut H) {}
    }
    impl AzRefAny {
        pub fn new<T: 'static>(value: T) -> AzRefAny {
            AzRefAny { inner: std::rc::Rc::new(std::cell::RefCell::new(Box::new(value))) }
        }
        pub fn downcast_ref<T: 'static>(&mut self) -> Option<std::cell::Ref<'_, T>> {
            std::cell::Ref::filter_map(self.inner.borrow(), |b| b.downcast_ref::<T>()).ok()
        }
        pub fn downcast_mut<T: 'static>(&mut self) -> Option<std::cell::RefMut<'_, T>> {
            std::cell::RefMut::filter_map(self.inner.borrow_mut(), |b| b.downcast_mut::<T>()).ok()
        }
    }
'''

# More of them, as the checked code asks for them (a gap of the stub, not an error of the code).
EXTRA_RS = r'''
    // ---- hand-written extras of the real bindings that api.json does not list as functions ----
    impl<'a> From<&'a [u8]> for AzU8VecRef {
        fn from(bytes: &'a [u8]) -> AzU8VecRef { unimplemented!() }
    }
'''


def generate(api, scan_paths, extra=(), extra_rs_more=''):
    """The stub crate's lib.rs for the classes named in the Rust files under `scan_paths` (plus `extra`, class names), and its numbers."""
    load_api(api)
    extra = set(extra)
    words = ident_set(scan_paths)
    wanted = {w for w in words if w in classes} | extra
    wanted.discard('String')
    wanted.discard('RefAny')
    # closure over: the *Vec element of a wanted Vec, the payload of a wanted Option
    option_elem = {}
    vec_elem = {}
    for n, c in classes.items():
        if n.startswith('Option') and 'enum_fields' in c:
            for fd in c['enum_fields']:
                if 'Some' in fd and fd['Some'] and 'type' in fd['Some']:
                    option_elem[n] = fd['Some']['type']
        if n.endswith('Vec') and 'struct_fields' in c and any('ptr' in fd for fd in c['struct_fields']):
            el = n[:-3]
            ptr = c['struct_fields'][0].get('ptr', {}).get('type')
            if ptr:
                vec_elem[n] = ptr
    full = set(wanted)

    def returns_of(c):
        out = set()
        for kind in ('constructors', 'functions'):
            for fn, f in (c.get(kind) or {}).items():
                r = f.get('returns')
                if isinstance(r, dict):
                    out.add(r['type'].strip())
        return out

    # what the full classes' functions RETURN is full too (code reaches it by inference without naming it),
    # and the payload of an Option / the element of a Vec of those; two rounds
    # the classes a full class has in its fields and variants are full too: code reads `state.size.dimensions`
    # without ever naming WindowSize (a fixpoint: every class this adds has fields and returns of its own)
    rounds = 0
    grown = True
    while grown and rounds < 20:
        grown = False
        rounds += 1
        for n in list(full):
            if n not in classes or 'prim_alias' in classes[n]:
                continue
            for r in returns_of(classes[n]) | field_names(classes[n]):
                if r in classes and r not in HAND and r not in PRIMS and r not in full:
                    full.add(r)
                    grown = True
                    if r in option_elem and option_elem[r] in classes:
                        full.add(option_elem[r])
                    if r in vec_elem and vec_elem[r] in classes:
                        full.add(vec_elem[r])
    # callback typedefs a wanted function names are emitted as the typedef itself
    refs = set()
    for n in list(full):
        refs |= collect_names(classes[n], n in vec_elem)
    # the typedef of a wrapper argument
    for r in list(refs):
        t = callback_typedef_name(r)
        if t:
            refs.add(t)
    # options / vecs that a full class mentions are full too (tiny)
    for r in list(refs):
        if r in classes and (r in option_elem or r in vec_elem or 'callback_typedef' in classes[r]):
            full.add(r)
            refs |= collect_names(classes[r], r in vec_elem)
    changed = True
    while changed:
        changed = False
        for n in list(full):
            e = option_elem.get(n) or vec_elem.get(n)
            if e and e in classes and e not in full and e not in HAND and e not in PRIMS:
                full.add(e)
                changed = True
    full -= HAND
    refs = set()
    while True:
        before = (len(full), len(refs))
        for n in list(full):
            if n in classes:
                refs |= collect_names(classes[n], n in vec_elem)
        for r in list(refs):
            t = callback_typedef_name(r)
            if t and t not in full:
                refs.add(t)
                full.add(t)
        if (len(full), len(refs)) == before:
            break
    all_names = set(full) | {r for r in refs if r not in HAND and r not in PRIMS}
    # the elements of the vec / option wrappers must exist
    changed = True
    while changed:
        changed = False
        for n in list(all_names):
            c = classes.get(n)
            if not c:
                continue
            for e in ([vec_elem.get(n)] if n in vec_elem else []) + ([option_elem.get(n)] if n in option_elem else []):
                if e and e not in all_names and e not in PRIMS and e not in HAND:
                    all_names.add(e)
                    changed = True
    all_names -= HAND
    out = []
    for n in sorted(all_names):
        if n not in classes:
            out.append('pub struct %s;\n%s' % (az(n), impls(az(n), ['Debug', 'Clone', 'Copy', 'PartialEq', 'Eq', 'PartialOrd', 'Ord', 'Hash', 'Default'])))
            continue
        emit_class(n, n in full or n in option_elem or n in vec_elem, out, option_elem, vec_elem)
    body = '\n\n'.join(out)
    mods = {}
    for n in sorted(all_names | HAND):
        m = module_of.get(n, 'types')
        mods.setdefault(m, []).append(n)
    reexports = []
    for m, names in sorted(mods.items()):
        reexports.append('pub mod %s {\n%s\n}' % (m, '\n'.join('    pub use super::ffi::%s as %s;' % (az(n), n) for n in names)))
    pre = [n for n in PRELUDE if n in all_names or n in HAND]
    prelude = 'pub mod prelude {\n%s\n}' % '\n'.join('    pub use super::ffi::%s as %s;' % (az(n), n) for n in pre)
    hand, extra_rs = HAND_RS, EXTRA_RS + extra_rs_more
    text = '#![allow(warnings)]\n#![allow(clippy::all)]\n\npub mod ffi {\n    use super::*;\n%s\n\n%s\n\n%s\n}\n\n%s\n\n%s\n' % (hand, body, extra_rs, '\n\n'.join(reexports), prelude)
    return text, {'classes': len(all_names), 'full': len(full), 'lines': text.count('\n')}




# ---- the workspace -------------------------------------------------------------------------------------------------------------------------

SKIP_DIRS = {'target', '.git', 'node_modules', 'third_party', 'experiments', '.claude-agents'}
DEP_TABLES = ('dependencies', 'dev-dependencies', 'build-dependencies')
# what a package named without features is checked with: the shared UI of the apps is behind this feature
DEFAULT_FEATURES = {'azlin-appkit': 'azul'}


def read_toml(path):
    with open(path, 'rb') as f:
        return tomllib.load(f)


def all_manifests(root):
    """Every Cargo.toml below `root` that parses, as {path: manifest}."""
    out = {}
    for base, dirs, names in os.walk(root):
        dirs[:] = [d for d in dirs if d not in SKIP_DIRS]
        if 'Cargo.toml' in names:
            path = Path(base) / 'Cargo.toml'
            try:
                out[path] = read_toml(path)
            except (OSError, tomllib.TOMLDecodeError):
                continue
    return out


def packages_by_name(manifests):
    """{package name: its folder}; the first of two folders that name the same package wins."""
    out = {}
    for path, m in sorted(manifests.items()):
        name = (m.get('package') or {}).get('name')
        if name and name not in out:
            out[name] = path.parent.resolve()
    return out


def dep_specs(manifest):
    """Every dependency of a manifest as {key: spec dict}: the plain, dev and build tables, and the target-specific ones."""
    out = {}
    tables = [manifest] + [t for t in (manifest.get('target') or {}).values() if isinstance(t, dict)]
    for table in tables:
        for sect in DEP_TABLES:
            for key, spec in (table.get(sect) or {}).items():
                out.setdefault(key, spec if isinstance(spec, dict) else {'version': spec})
    return out


def azul_keys(manifest):
    """The names the manifest gives its azul-dll dependency (usually `azul`, by `package = "azul-dll"`)."""
    return sorted(k for k, s in dep_specs(manifest).items() if k == 'azul-dll' or s.get('package') == 'azul-dll')


def azul_features(manifests):
    """Every feature of azul-dll that any manifest of the workspace asks for: in a dependency's `features`, or as `<name>/<feature>` in a `[features]` entry."""
    out = set()
    for m in manifests.values():
        keys = azul_keys(m)
        if not keys:
            continue
        specs = dep_specs(m)
        for key in keys:
            out.update(specs[key].get('features') or [])
        for items in (m.get('features') or {}).values():
            for item in items:
                for key in keys:
                    hit = re.match(r'^%s\??/(.+)$' % re.escape(key), item)
                    if hit:
                        out.add(hit.group(1))
    return out


def closure(by_name, names):
    """The folders of the packages `names` and of every package they use by `path` (azul-dll excluded: the stub stands in for it), as {folder: manifest}."""
    seen = {}
    todo = []
    for n in names:
        if n not in by_name:
            raise SystemExit('no package named %r in the workspace' % n)
        todo.append(by_name[n])
    while todo:
        folder = todo.pop()
        if folder in seen:
            continue
        manifest = read_toml(folder / 'Cargo.toml')
        seen[folder] = manifest
        for key, spec in dep_specs(manifest).items():
            if spec.get('path') and not (key == 'azul-dll' or spec.get('package') == 'azul-dll'):
                todo.append((folder / spec['path']).resolve())
    return seen


def stub_manifest(version, features):
    """The manifest of the stub crate: the package azul-dll (lib `azul`) with every feature of it that any manifest asks for, empty."""
    lines = [
        '[package]',
        'name = "azul-dll"',
        'version = "%s"' % version,
        'edition = "2021"',
        'publish = false',
        'build = false',
        'autobins = false',
        'autoexamples = false',
        'autotests = false',
        'autobenches = false',
        '',
        '[lib]',
        'name = "azul"',
        'path = "src/lib.rs"',
        '',
        '[features]',
    ]
    lines += ['"%s" = []' % f for f in sorted(features)]
    return '\n'.join(lines) + '\n'


def stub_for(root, names, extra_rs_more=''):
    """What the stub must hold for the packages `names`: (lib.rs text, numbers, manifest text, the folders scanned)."""
    manifests = all_manifests(root)
    by_name = packages_by_name(manifests)
    used = closure(by_name, names)
    scanned = sorted(d for d, m in used.items() if azul_keys(m))
    api = read_api(root)
    text, stats = generate(api, scanned, extra_rs_more=extra_rs_more)
    version = (read_toml(root / 'dll' / 'Cargo.toml').get('package') or {}).get('version', '0.0.0')
    return text, stats, stub_manifest(version, azul_features(manifests)), scanned


def read_api(root):
    import json
    with open(root / 'api.json', encoding='utf-8') as f:
        data = json.load(f)
    versions = sorted(data)
    return data[versions[-1]]['api']


def swap_in_stub(root, lib_text, manifest_text):
    """Puts the stub in the place of dll/ (its manifest and src/lib.rs): the crate everything names `azul-dll` is the stub from now on."""
    dll = Path(root) / 'dll'
    (dll / 'src').mkdir(parents=True, exist_ok=True)
    (dll / 'Cargo.toml').write_text(manifest_text, encoding='utf-8')
    (dll / 'src' / 'lib.rs').write_text(lib_text, encoding='utf-8')


# ---- the check -----------------------------------------------------------------------------------------------------------------------------

def parse_packages(specs):
    """`name` or `name:feature,feature` -> [(name, features text)]; azul-appkit alone means its `azul` feature."""
    out = []
    for spec in specs:
        name, _, feats = spec.partition(':')
        out.append((name, feats or DEFAULT_FEATURES.get(name, '')))
    return out


def commands(packages, targets=(), no_clippy=()):
    """The gate's own commands for every package: check of the library and the tests, and clippy of every target, -D warnings (not of a package named in
    `no_clippy`: a crate whose lints are not this work's); then a library check per extra target."""
    plan = []
    for name, feats in packages:
        feature_args = ['--features', feats] if feats else []
        plan.append(('%s check' % name, ['cargo', 'check', '-p', name] + feature_args + ['--lib', '--tests']))
        for target in targets:
            plan.append(('%s check %s' % (name, target), ['cargo', 'check', '-p', name] + feature_args + ['--lib', '--target', target]))
        if name in no_clippy:
            continue
        # the stub's types are no `repr(C)`: the FFI-safety lints of the `extern "C"` callbacks are the stub's and are allowed
        plan.append(('%s clippy' % name, ['cargo', 'clippy', '-p', name] + feature_args + ['--all-targets', '--no-deps', '--', '-D', 'warnings', '-A', 'improper_ctypes_definitions', '-A', 'improper_ctypes']))
    return plan


def call_and_tee(argv, cwd):
    """Runs a command, shows its output as it comes and keeps the lines: (exit code, lines)."""
    lines = []
    with subprocess.Popen(argv, cwd=str(cwd), stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors='replace') as process:
        for line in process.stdout:
            sys.stdout.write(line)
            lines.append(line.rstrip('\n'))
        return process.wait(), lines


def error_digest(lines, limit=40):
    """The distinct errors of a cargo log as `file:line: message` (the first `limit`), so that a long log is read in one screen."""
    out = []
    pending = None
    for line in lines:
        hit = re.match(r'^error(?:\[(E\d+)\])?: (.+)$', line)
        if hit:
            message = hit.group(2)
            pending = None if message.startswith(('aborting due to', 'could not compile', 'warnings emitted')) else message
            continue
        where = re.match(r'^\s*--> (\S+)', line)
        if where and pending:
            entry = '%s: %s' % (where.group(1), pending)
            if entry not in out:
                out.append(entry)
            pending = None
    return out[:limit]


def run_all(plan, cwd, runner=None):
    """Runs every command (one failing does not stop the next: all the errors in one run); [(label, exit code, error digest)]."""
    runner = runner or call_and_tee
    results = []
    for label, argv in plan:
        print('=== STUB %s: %s ===' % (label, ' '.join(argv)), flush=True)
        started = time.time()
        answer = runner(argv, cwd)
        code, lines = answer if isinstance(answer, tuple) else (answer, [])
        print('=== STUB %s: exit %d (%.0fs) ===' % (label, code, time.time() - started), flush=True)
        results.append((label, code, error_digest(lines) if code else []))
    return results


def summary(results):
    lines = ['STUB %-40s %s' % (label, 'ok' if code == 0 else 'exit %d' % code) for label, code, _ in results]
    failed = [label for label, code, _ in results if code != 0]
    for label, code, digest in results:
        if digest:
            lines.append('STUB ERRORS of %s (%d distinct, file:line: message):' % (label, len(digest)))
            lines += ['STUB   ' + entry for entry in digest]
    lines.append('STUB RESULT %s' % ('every command passed' if not failed else '%d of %d failed: %s' % (len(failed), len(results), ', '.join(failed))))
    if failed:
        lines.append('STUB NOTE an error that names an item of the azul API which api.json lists (a method, an impl, a conversion) is a gap of the stub: add it to EXTRA_RS of scripts/ci/api_stub_check.py;')
        lines.append('STUB NOTE anything else is the code\'s: a wrong argument count, a missing method, a type that is not the one api.json says, a lint.')
    return '\n'.join(lines)


def main(argv=None, runner=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest='cmd', required=True)
    gen = sub.add_parser('gen', help='write the stub crate for the packages to a folder (no swap, no build)')
    gen.add_argument('out')
    gen.add_argument('packages', nargs='+')
    gen.add_argument('--extra-rs', action='append', default=[], help='a file of Rust items appended inside the stub (what api.json does not list yet)')
    chk = sub.add_parser('check', help='swap the stub in for dll/ and check the packages (CI runner only, or --in-place)')
    chk.add_argument('packages', nargs='+')
    chk.add_argument('--extra-rs', action='append', default=[], help='a file of Rust items appended inside the stub (a function the sources have and api.json does not list yet: the gate\'s autofix step adds it)')
    chk.add_argument('--target', action='append', default=[], help='also `cargo check --lib --target <triple>` (the platform the runner is not)')
    chk.add_argument('--no-clippy', action='append', default=[], metavar='PACKAGE', help='check this package but do not lint it (a crate whose lints are another work\'s, e.g. a kit with lints of its own); may be repeated')
    chk.add_argument('--in-place', action='store_true', help='allow changing this checkout (dll/Cargo.toml, dll/src/lib.rs, Cargo.lock) outside CI')
    chk.add_argument('--dry-run', action='store_true', help='print the plan and write nothing')
    chk.add_argument('--then', default='', metavar='COMMAND', help='after the stub is swapped in, run this shell command instead of the checks (a test run against the stub: its exit code is the answer)')
    ap.add_argument('--root', default=str(ROOT))
    args = ap.parse_args(argv)
    root = Path(args.root).resolve()
    names = [name for name, _ in parse_packages(args.packages)]
    extra_rs = ''.join(Path(f).read_text(encoding='utf-8') + '\n' for f in args.extra_rs)
    if args.cmd == 'gen':
        text, stats, manifest, scanned = stub_for(root, names, extra_rs)
        out = Path(args.out)
        (out / 'src').mkdir(parents=True, exist_ok=True)
        (out / 'Cargo.toml').write_text(manifest, encoding='utf-8')
        (out / 'src' / 'lib.rs').write_text(text, encoding='utf-8')
        print('stub: %(classes)d classes (%(full)d full), %(lines)d lines, from %(n)d crates that use azul, in %(out)s' % dict(stats, n=len(scanned), out=out))
        return 0
    plan = commands(parse_packages(args.packages), args.target, args.no_clippy)
    if args.dry_run:
        for label, cmd in plan:
            print('%s: %s' % (label, ' '.join(cmd)))
        return 0
    if os.environ.get('GITHUB_ACTIONS') != 'true' and not args.in_place:
        print('refusing to change this checkout (the stub takes the place of dll/): run it on a CI runner, or pass --in-place', file=sys.stderr)
        return 2
    text, stats, manifest, scanned = stub_for(root, names, extra_rs)
    print('stub: %(classes)d classes (%(full)d full), %(lines)d lines, from %(n)d crates that use azul' % dict(stats, n=len(scanned)), flush=True)
    swap_in_stub(root, text, manifest)
    if args.then:
        print('=== STUB then: %s ===' % args.then, flush=True)
        return subprocess.call(['bash', '-c', args.then], cwd=str(root))
    results = run_all(plan, root, runner)
    print(summary(results))
    return 0 if all(code == 0 for _, code, _ in results) else 1


if __name__ == '__main__':
    sys.exit(main())
