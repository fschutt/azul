//! Reads `api.txt` and `use_cases.txt`, and checks the steps against the API.
//!
//! Both files are small line formats, described at the top of each file. Every problem names its
//! line. A use case that calls something the API does not list fails the build.

use super::model::*;
use std::collections::BTreeMap;

/// The constants of `use_cases.txt`: a name and the string it stands for.
type Consts = BTreeMap<String, String>;

/// Drops the comment lines and the blank lines, and keeps the number of every line that is left.
fn lines(text: &str) -> Vec<(usize, &str)> {
    text.lines()
        .enumerate()
        .map(|(i, l)| (i + 1, l.trim()))
        .filter(|(_, l)| !l.is_empty() && !l.starts_with('#'))
        .collect()
}

fn is_ident(s: &str) -> bool {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn is_type_name(s: &str) -> bool {
    is_ident(s) && s.chars().next().is_some_and(|c| c.is_ascii_uppercase())
}

/// The scalar types a class, an argument or a return can have besides `string` and `u64`.
const SCALARS: &[&str] = &["i64", "u32", "u16", "bool", "bytes", "strings"];

/// True when `s` is a type the API lists: a scalar, an optional (`string?`), a list of a class
/// (`list StorageLink`) or the name of an enum or a class. A class may be listed below its use, so
/// a name is checked once the whole file is read ([`check_api`]).
fn is_listed_type(s: &str) -> bool {
    let s = s.trim();
    if let Some(inner) = s.strip_suffix('?') {
        return matches!(inner, "string" | "u64") || SCALARS.contains(&inner);
    }
    if let Some(class) = s.strip_prefix("list ") {
        return is_type_name(class.trim());
    }
    SCALARS.contains(&s) || is_type_name(s)
}

fn parse_ty(s: &str, api: &Api) -> Result<Ty, String> {
    match s {
        "string" => Ok(Ty::Str),
        "u64" => Ok(Ty::U64),
        other if api.enum_def(other).is_some() => Ok(Ty::Enum(other.to_string())),
        other if is_listed_type(other) => Ok(Ty::Other(other.to_string())),
        other => Err(format!("unknown type `{other}`")),
    }
}

/// Reads the planned API.
pub fn parse_api(text: &str) -> Result<Api, String> {
    // Two passes: the enums first, so that an argument can name an enum written below it.
    let all = lines(text);
    let mut api = Api::default();
    for (no, line) in &all {
        if let Some(rest) = line.strip_prefix("enum ") {
            let mut words = rest.split_whitespace();
            let name = words.next().unwrap_or("");
            let variants: Vec<String> = words.map(str::to_string).collect();
            if !is_type_name(name) || variants.is_empty() {
                return Err(format!("api.txt line {no}: an enum needs a name and variants"));
            }
            api.enums.push(EnumDef {
                name: name.to_string(),
                variants,
            });
        }
    }
    let mut pending: Vec<(usize, String, bool, String)> = Vec::new();
    for (no, line) in &all {
        if line.starts_with("enum ") {
            continue;
        }
        if let Some(name) = line.strip_prefix("class ") {
            if !is_type_name(name.trim()) {
                return Err(format!("api.txt line {no}: `{name}` is not a class name"));
            }
            api.classes.push(Class {
                name: name.trim().to_string(),
                fields: Vec::new(),
                methods: Vec::new(),
            });
            continue;
        }
        let Some(class_name) = api.classes.last().map(|c| c.name.clone()) else {
            return Err(format!("api.txt line {no}: `{line}` is outside of a class"));
        };
        if let Some(rest) = line.strip_prefix("field ") {
            let rest = rest.trim();
            let Some((name, ty)) = rest.split_once(char::is_whitespace) else {
                return Err(format!("api.txt line {no}: a field is `field <name> <type>`"));
            };
            if !is_ident(name) {
                return Err(format!("api.txt line {no}: `{name}` is not a field name"));
            }
            let ty = parse_ty(ty.trim(), &api).map_err(|e| format!("api.txt line {no}: {e}"))?;
            if let Some(class) = api.classes.last_mut() {
                class.fields.push(Field {
                    name: name.to_string(),
                    ty,
                });
            }
            continue;
        }
        let (is_static, rest) = if let Some(r) = line.strip_prefix("static ") {
            (true, r)
        } else if let Some(r) = line.strip_prefix("method ") {
            (false, r)
        } else {
            return Err(format!("api.txt line {no}: cannot read `{line}`"));
        };
        pending.push((*no, class_name, is_static, rest.to_string()));
    }
    // The methods are read after every class is known, so that a return type may name a class
    // written below it.
    for (no, class, is_static, rest) in pending {
        let method =
            parse_method(&api, is_static, &rest).map_err(|e| format!("api.txt line {no}: {e}"))?;
        if let Some(class) = api.classes.iter_mut().find(|c| c.name == class) {
            class.methods.push(method);
        }
    }
    check_api(&api)?;
    Ok(api)
}

fn parse_method(api: &Api, is_static: bool, rest: &str) -> Result<Method, String> {
    let open = rest.find('(').ok_or("a method needs `(`")?;
    let close = rest.find(')').ok_or("a method needs `)`")?;
    let name = rest[..open].trim();
    if !is_ident(name) {
        return Err(format!("`{name}` is not a method name"));
    }
    let mut params = Vec::new();
    for part in rest[open + 1..close].split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let (pname, pty) = part
            .split_once(':')
            .ok_or_else(|| format!("argument `{part}` needs `name: type`"))?;
        if !is_ident(pname.trim()) {
            return Err(format!("`{pname}` is not an argument name"));
        }
        params.push(Param {
            name: pname.trim().to_string(),
            ty: parse_ty(pty.trim(), api)?,
        });
    }
    let ret = rest[close + 1..]
        .trim()
        .strip_prefix("->")
        .ok_or("a method needs `-> <return>`")?
        .trim();
    let (ret, fallible) = match ret.strip_suffix('!') {
        Some(r) => (r.trim(), true),
        None => (ret, false),
    };
    let ret = if ret == "unit" {
        Ret::Unit
    } else if let Some(class) = ret.strip_prefix("list ") {
        Ret::List(class.trim().to_string())
    } else if ret == "string" || ret == "strings" || ret == "bool" {
        Ret::Other(ret.to_string())
    } else {
        Ret::Class(ret.to_string())
    };
    Ok(Method {
        name: name.to_string(),
        is_static,
        params,
        ret,
        fallible,
    })
}

fn check_api(api: &Api) -> Result<(), String> {
    if api.class(ERROR_CLASS).is_none() {
        return Err(format!("api.txt lists no class `{ERROR_CLASS}`"));
    }
    // A listed type that names something must name an enum or a class of the file.
    let known = |ty: &Ty| -> Option<String> {
        let Ty::Other(t) = ty else { return None };
        let name = t.strip_prefix("list ").unwrap_or(t).trim();
        let is_name = name.chars().next().is_some_and(|c| c.is_ascii_uppercase());
        (is_name && api.class(name).is_none() && api.enum_def(name).is_none())
            .then(|| name.to_string())
    };
    for class in &api.classes {
        for f in &class.fields {
            if let Some(name) = known(&f.ty) {
                return Err(format!(
                    "api.txt: the field {}.{} has the unknown type `{name}`",
                    class.name, f.name
                ));
            }
        }
        for m in &class.methods {
            if let Ret::Class(c) | Ret::List(c) = &m.ret {
                if api.class(c).is_none() {
                    return Err(format!(
                        "api.txt: {}.{} returns the unknown class `{c}`",
                        class.name, m.name
                    ));
                }
            }
            for p in &m.params {
                if let Some(name) = known(&p.ty) {
                    return Err(format!(
                        "api.txt: the argument {} of {}.{} has the unknown type `{name}`",
                        p.name, class.name, m.name
                    ));
                }
            }
        }
    }
    Ok(())
}

/// A step as it stands in the file, before it is checked.
#[derive(Debug, Clone)]
enum Node {
    Line(usize, String),
    Each(usize, String, Vec<Node>),
}

/// A use case as it stands in the file.
struct RawCase {
    id: String,
    title: String,
    /// Empty for none: the title says it.
    text: String,
    body: Vec<Node>,
}

fn parse_nodes<'a>(
    iter: &mut std::iter::Peekable<std::vec::IntoIter<(usize, &'a str)>>,
) -> Result<Vec<Node>, String> {
    let mut out = Vec::new();
    loop {
        let Some((no, line)) = iter.next() else {
            return Err("a block is not closed with `end`".to_string());
        };
        if line == "end" {
            return Ok(out);
        }
        if let Some(head) = line.strip_prefix("each ") {
            let body = parse_nodes(iter)?;
            out.push(Node::Each(no, head.trim().to_string(), body));
        } else {
            out.push(Node::Line(no, line.to_string()));
        }
    }
}

fn raw_cases(text: &str) -> Result<(Vec<RawCase>, Consts), String> {
    let mut iter = lines(text).into_iter().peekable();
    let mut cases = Vec::new();
    let mut consts = Consts::new();
    while let Some((no, line)) = iter.next() {
        if let Some(rest) = line.strip_prefix("const ") {
            if !cases.is_empty() {
                return Err(format!("use_cases.txt line {no}: a constant comes before the first use case"));
            }
            let (name, value) = rest
                .split_once('=')
                .ok_or_else(|| format!("use_cases.txt line {no}: a constant is `const <name> = \"text\"`"))?;
            let (name, value) = (name.trim(), value.trim());
            if !is_ident(name) || is_type_name(name) {
                return Err(format!("use_cases.txt line {no}: `{name}` is not a name for a constant"));
            }
            if !is_quoted(value) {
                return Err(format!("use_cases.txt line {no}: the value of `{name}` is a quoted string"));
            }
            if consts.insert(name.to_string(), unquote(value)).is_some() {
                return Err(format!("use_cases.txt line {no}: the constant `{name}` is set twice"));
            }
            continue;
        }
        let Some(id) = line.strip_prefix("usecase ") else {
            return Err(format!("use_cases.txt line {no}: expected `usecase <id>`, found `{line}`"));
        };
        let mut title = None;
        let mut text = None;
        while let Some((_, l)) = iter.peek() {
            if let Some(t) = l.strip_prefix("title ") {
                title = Some(t.trim().to_string());
            } else if let Some(t) = l.strip_prefix("text ") {
                text = Some(t.trim().to_string());
            } else {
                break;
            }
            iter.next();
        }
        let body = parse_nodes(&mut iter).map_err(|e| format!("use case `{id}`: {e}"))?;
        cases.push(RawCase {
            id: id.trim().to_string(),
            title: title.ok_or_else(|| format!("use case `{id}` has no title"))?,
            text: text.unwrap_or_default(),
            body,
        });
    }
    Ok((cases, consts))
}

/// Splits `text` into words and quoted strings. A string keeps its quotes and its escapes.
fn tokens(text: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
        } else if c == '"' {
            let mut tok = String::from('"');
            chars.next();
            loop {
                match chars.next() {
                    None => return Err(format!("a string is not closed: {text}")),
                    Some('\\') => {
                        tok.push('\\');
                        if let Some(n) = chars.next() {
                            tok.push(n);
                        }
                    }
                    Some('"') => {
                        tok.push('"');
                        break;
                    }
                    Some(ch) => tok.push(ch),
                }
            }
            out.push(tok);
        } else {
            let mut tok = String::new();
            while let Some(&ch) = chars.peek() {
                if ch.is_whitespace() || ch == '"' {
                    break;
                }
                tok.push(ch);
                chars.next();
            }
            out.push(tok);
        }
    }
    Ok(out)
}

/// The text of a quoted token, with its escapes resolved.
fn unquote(tok: &str) -> String {
    let inner = &tok[1..tok.len() - 1];
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(n) = chars.next() {
                out.push(n);
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn is_quoted(tok: &str) -> bool {
    tok.len() >= 2 && tok.starts_with('"') && tok.ends_with('"')
}

/// Reads and checks the use cases.
pub fn parse_cases(text: &str, api: &Api) -> Result<Vec<Case>, String> {
    let mut cases = Vec::new();
    let (raws, consts) = raw_cases(text)?;
    for raw in raws {
        let mut scope = Scope::new();
        let steps = lower_nodes(api, &consts, &raw.body, &mut scope)
            .map_err(|e| format!("use case `{}`: {e}", raw.id))?;
        cases.push(Case {
            id: raw.id,
            title: raw.title,
            text: raw.text,
            steps,
        });
    }
    let mut seen: Vec<&str> = Vec::new();
    for c in &cases {
        if seen.contains(&c.id.as_str()) {
            return Err(format!("the use case `{}` is listed twice", c.id));
        }
        seen.push(&c.id);
    }
    Ok(cases)
}

fn lower_nodes(api: &Api, consts: &Consts, nodes: &[Node], scope: &mut Scope) -> Result<Vec<Stmt>, String> {
    let mut out = Vec::new();
    for node in nodes {
        match node {
            Node::Each(no, head, body) => {
                let words: Vec<&str> = head.split_whitespace().collect();
                let [item, "in", list] = words.as_slice() else {
                    return Err(format!("line {no}: an each is `each <item> in <list>`"));
                };
                let Some(VarTy::List(elem)) = scope.get(*list).cloned() else {
                    return Err(format!("line {no}: `{list}` is not a list"));
                };
                scope.insert(item.to_string(), VarTy::Class(elem.clone()));
                let body = lower_nodes(api, consts, body, scope)?;
                scope.remove(*item);
                out.push(Stmt::Each {
                    item: item.to_string(),
                    list: list.to_string(),
                    elem,
                    body,
                });
            }
            Node::Line(no, line) => {
                out.push(lower_line(api, consts, *no, line, scope).map_err(|e| format!("line {no}: {e}"))?);
            }
        }
    }
    Ok(out)
}

fn lower_line(api: &Api, consts: &Consts, _no: usize, line: &str, scope: &mut Scope) -> Result<Stmt, String> {
    if let Some(rest) = line.strip_prefix("say ") {
        return lower_say(api, rest, scope);
    }
    if let Some(rest) = line.strip_prefix("let ") {
        let (var, call) = rest
            .split_once('=')
            .ok_or("a let is `let <var> = <call>`")?;
        let var = var.trim();
        if !is_ident(var) {
            return Err(format!("`{var}` is not a variable name"));
        }
        if scope.contains_key(var) {
            return Err(format!("the variable `{var}` is made twice"));
        }
        let call = lower_call(api, consts, call.trim(), scope)?;
        match &call.ret {
            Ret::Unit => return Err(format!("`{var}` would hold nothing: the call returns unit")),
            Ret::Class(c) => scope.insert(var.to_string(), VarTy::Class(c.clone())),
            Ret::List(c) => scope.insert(var.to_string(), VarTy::List(c.clone())),
            Ret::Other(t) => {
                return Err(format!(
                    "`{var}` would hold a `{t}`: the examples cannot keep that yet, call a method that returns a class"
                ))
            }
        };
        return Ok(Stmt::Let {
            var: var.to_string(),
            call,
        });
    }
    let call = lower_call(api, consts, line, scope)?;
    if call.ret != Ret::Unit {
        return Err("the result of this call is not used: write `let <var> = ...`".to_string());
    }
    Ok(Stmt::Do { call })
}

fn lower_say(api: &Api, rest: &str, scope: &Scope) -> Result<Stmt, String> {
    let mut parts = Vec::new();
    for tok in tokens(rest)? {
        if is_quoted(&tok) {
            parts.push(Part::Lit(unquote(&tok)));
            continue;
        }
        let (var, field) = tok
            .split_once('.')
            .ok_or_else(|| format!("`{tok}` is neither a string nor `<value>.<field>`"))?;
        let Some(VarTy::Class(class)) = scope.get(var) else {
            return Err(format!("`{var}` is not a value"));
        };
        let f = api
            .field(class, field)
            .ok_or_else(|| format!("{class} has no field `{field}`"))?;
        parts.push(match &f.ty {
            Ty::Str => Part::Str {
                var: var.to_string(),
                field: field.to_string(),
            },
            ty if ty.is_number() => Part::Int {
                var: var.to_string(),
                field: field.to_string(),
            },
            Ty::Enum(_) | Ty::Other(_) | Ty::U64 => {
                return Err(format!("{class}.{field} cannot be printed"))
            }
        });
    }
    if parts.is_empty() {
        return Err("a say prints something".to_string());
    }
    Ok(Stmt::Say { parts })
}

fn lower_call(api: &Api, consts: &Consts, text: &str, scope: &Scope) -> Result<Call, String> {
    let open = text.find('(').ok_or("a call needs `(`")?;
    if !text.ends_with(')') {
        return Err("a call ends with `)`".to_string());
    }
    let target = &text[..open];
    let (head, method) = target
        .split_once('.')
        .ok_or_else(|| format!("`{target}` is neither `Type.function` nor `value.method`"))?;
    let (recv, class) = if is_type_name(head) {
        (Recv::Static(head.to_string()), head.to_string())
    } else {
        match scope.get(head) {
            Some(VarTy::Class(c)) => (Recv::Var(head.to_string()), c.clone()),
            _ => return Err(format!("`{head}` is not a value")),
        }
    };
    let m = api
        .method(&class, method)
        .ok_or_else(|| format!("{class} has no `{method}`"))?;
    if m.is_static != matches!(recv, Recv::Static(_)) {
        return Err(format!(
            "{class}.{method} is {}",
            if m.is_static { "a function of the type" } else { "a method of a value" }
        ));
    }
    let arg_tokens = tokens(&text[open + 1..text.len() - 1].replace(',', " "))?;
    if arg_tokens.len() != m.params.len() {
        return Err(format!(
            "{class}.{method} takes {} arguments, not {}",
            m.params.len(),
            arg_tokens.len()
        ));
    }
    let mut args = Vec::new();
    for (tok, param) in arg_tokens.iter().zip(&m.params) {
        args.push(match &param.ty {
            Ty::Str if is_quoted(tok) => Arg::Str(unquote(tok)),
            Ty::Str if consts.contains_key(tok.as_str()) => Arg::Str(consts[tok.as_str()].clone()),
            ty if ty.is_number() && tok.chars().all(|c| c.is_ascii_digit()) && !tok.is_empty() => {
                Arg::Int(tok.parse().map_err(|_| format!("`{tok}` is too large"))?)
            }
            Ty::Enum(e) => {
                let (ty, variant) = tok
                    .split_once('.')
                    .ok_or_else(|| format!("`{tok}` is not `{e}.<variant>`"))?;
                let def = api.enum_def(e).unwrap();
                if ty != e || !def.variants.iter().any(|v| v == variant) {
                    return Err(format!("`{tok}` is not a variant of {e}"));
                }
                Arg::Enum {
                    ty: ty.to_string(),
                    variant: variant.to_string(),
                }
            }
            Ty::Other(t) if !param.ty.is_number() => {
                return Err(format!(
                    "argument `{}` of {class}.{method} is a `{t}`: an example cannot write one yet",
                    param.name
                ))
            }
            _ => {
                return Err(format!(
                    "argument `{}` of {class}.{method} has the wrong type: `{tok}`",
                    param.name
                ))
            }
        });
    }
    Ok(Call {
        recv,
        class,
        method: method.to_string(),
        args,
        params: m.params.clone(),
        ret: m.ret.clone(),
        fallible: m.fallible,
    })
}
