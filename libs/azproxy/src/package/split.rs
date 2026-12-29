//! The two halves of a PHP site whose pages run in the visitor's browser and whose server functions do not (DESIGN 3B.2).
//!
//! - The browser's half: the files that the pages reach, with a call in the place of the body of each server function. What only a server
//!   function used (its helpers, the kit of the payment company) is not in it.
//! - The server's half is the site as it is: the version holds all files anyway, and gives no source out. Beside it stands one more file that
//!   loads the code of the functions ([`Split::boot`]).
//!
//! It stops with a sentence, and nothing is packaged, when a function is not found or cannot be called from outside, and when a file of the
//! browser's half still holds a secret, asks for one, or uses the kit of a payment or a mail service. It moves no function by itself: the list
//! in `azproxy.json` decides.

use std::collections::{BTreeMap, BTreeSet};

use azlin_sdt::sitemeta_web::{Code, ServerFunction};

use super::{
    outline::{short, Func, Outline, Uses},
    phpscan::{includes, lex, Base, Include},
    secrets::{scan_file, Class, DEFAULT_SCAN},
    walk::{join, parent},
};

/// Namespaces and classes of kits that work with a secret of the site: they have no place in a browser.
static SERVER_KITS: &[&str] = &["stripe\\", "paypal\\", "paypalcheckoutsdk\\", "braintree\\", "mollie\\", "adyen\\", "klarna\\", "square\\", "phpmailer", "swift_", "symfony\\component\\mailer\\", "aws\\", "twilio\\", "sendgrid"];

/// Something that stops the packaging.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Problem {
    /// The function or the file it is about, with its line when there is one.
    pub place: String,
    pub why: String,
}

impl std::fmt::Display for Problem {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "{}: {}", self.place, self.why)
    }
}

/// What [`split`] made.
#[derive(Clone, Debug, Default)]
pub struct Split {
    /// The PHP files of the browser's half, by their path in the site.
    pub browser: BTreeMap<String, Vec<u8>>,
    /// The file that loads the code of the functions on the server; it lies two folders below the root of the site.
    pub boot: String,
    pub problems: Vec<Problem>,
    /// What the person may want to know: files that are left out, helpers that were emptied.
    pub notes: Vec<String>,
}

/// The files of a site and what they declare.
struct Files<'a> {
    list: BTreeMap<&'a str, (&'a [u8], Outline)>,
    /// The files that define a class or a function, by its name in lower case without the namespace.
    classes: BTreeMap<String, Vec<&'a str>>,
    functions: BTreeMap<String, Vec<&'a str>>,
}

/// A server function and where its code is.
struct Placed<'a> {
    function: &'a ServerFunction,
    file: &'a str,
    /// The place in [`Outline::functions`] of the file.
    at: usize,
}

fn code_text(code: &Code) -> String {
    match code {
        Code::Method { class, method } => format!("{class}::{method}"),
        Code::Function(name) => name.clone(),
        Code::Module { file, function } => format!("{file}::{function}"),
    }
}

fn is_code(code: &Code, found: &Func) -> bool {
    match code {
        Code::Method { class, method } => found.class.as_ref().is_some_and(|have| have.eq_ignore_ascii_case(class)) && found.name.eq_ignore_ascii_case(method),
        Code::Function(name) => found.class.is_none() && found.name.eq_ignore_ascii_case(name),
        // Its code is in no PHP file.
        Code::Module { .. } => false,
    }
}

impl<'a> Files<'a> {
    fn read(files: &'a BTreeMap<String, Vec<u8>>) -> Files<'a> {
        let mut out = Files { list: BTreeMap::new(), classes: BTreeMap::new(), functions: BTreeMap::new() };
        for (path, bytes) in files {
            let outline = Outline::read(bytes);
            for class in &outline.classes {
                out.classes.entry(short(&class.name)).or_default().push(path);
            }
            for function in outline.functions.iter().filter(|function| function.class.is_none()) {
                out.functions.entry(function.short()).or_default().push(path);
            }
            out.list.insert(path, (bytes, outline));
        }
        out
    }

    /// The files that code with these uses needs: the ones that define a class or a plain function that it names.
    fn needed(&self, uses: &Uses) -> BTreeSet<&'a str> {
        let classes = uses.classes.iter().filter_map(|name| self.classes.get(name));
        let functions = uses.functions.iter().filter_map(|name| self.functions.get(name));
        classes.chain(functions).flatten().copied().collect()
    }

    /// The files that a file includes by a path that is written out, each with the line of the include.
    fn included(&self, path: &str, bytes: &[u8]) -> Vec<(usize, &'a str)> {
        let mut out = Vec::new();
        for Include { target, base, line } in includes(bytes, &lex(bytes, false)) {
            let folder = if base == Base::Root { "" } else { parent(path) };
            let found = join(folder, target.trim_start_matches('/')).into_iter().chain(join("", &target)).find_map(|path| self.list.get_key_value(path.as_str()).map(|(path, _)| *path));
            out.extend(found.map(|file| (line, file)));
        }
        out
    }
}

/// The value that a call passes for a parameter: the variable itself.
fn stub(function: &ServerFunction, found: &Func) -> String {
    let fields: Vec<String> = function.input.iter().filter(|field| found.params.iter().any(|param| param.name == field.name)).map(|field| format!("'{0}' => ${0}", field.name)).collect();
    // A function that takes one list gets all fields in it.
    let argument = match found.params.as_slice() {
        [one] if fields.is_empty() && !function.input.is_empty() => format!("${}", one.name),
        _ => format!("[{}]", fields.join(", ")),
    };
    let call = format!("\\Azl\\call('{}', {argument})", function.name);
    match (found.returns.as_str(), function.output.as_slice()) {
        ("void" | "never", _) => format!(" {call}; "),
        // One plain value goes over the line under the name `value`.
        (_, [only]) if only.name == "value" => format!(" return {call}['value']; "),
        _ => format!(" return {call}; "),
    }
}

/// Checks that the function can be called with the fields that the file names, and with nothing that a visitor must not choose.
fn check_params(function: &ServerFunction, found: &Func, problems: &mut Vec<Problem>) {
    let mut wrong = |why: String| problems.push(Problem { place: function.name.clone(), why });
    let code = code_text(&function.code);
    if found.odd_params {
        wrong(format!("{code} takes a parameter by reference or any number of them: a call over the line has plain values only"));
    }
    if function.hook.is_some() {
        if found.params.len() != 1 {
            wrong(format!("{code} is a webhook and takes one parameter: function (\\Azl\\Hook $hook)"));
        }
        return;
    }
    let named = |name: &str| function.input.iter().any(|field| field.name == name) || function.bind.iter().any(|(field, _)| field == name);
    if let [one] = found.params.as_slice() {
        if !named(&one.name) && ["", "array", "mixed"].contains(&one.kind.as_str()) {
            return;
        }
    }
    for param in found.params.iter().filter(|param| !param.optional && !named(&param.name)) {
        wrong(format!("{code} needs ${}, which is neither in input nor in bind of azproxy.json", param.name));
    }
    for name in function.input.iter().map(|field| &field.name).chain(function.bind.iter().map(|(field, _)| field)) {
        if !found.params.iter().any(|param| param.name == *name) {
            wrong(format!("{code} has no parameter ${name}, which azproxy.json names"));
        }
    }
}

/// Finds the code of each function.
fn place<'a>(files: &Files<'a>, functions: &'a [ServerFunction], problems: &mut Vec<Problem>) -> Vec<Placed<'a>> {
    let mut out = Vec::new();
    for function in functions {
        let mut found: Vec<(&'a str, usize)> = Vec::new();
        for (path, (_, outline)) in &files.list {
            found.extend(outline.functions.iter().enumerate().filter(|(_, have)| is_code(&function.code, have)).map(|(at, _)| (*path, at)));
        }
        let mut wrong = |why: String| problems.push(Problem { place: function.name.clone(), why });
        let code = code_text(&function.code);
        match found.as_slice() {
            [] => wrong(format!("no PHP file of the site has {code}")),
            [(file, at)] => out.push(Placed { function, file, at: *at }),
            [(first, _), (second, _), ..] => wrong(format!("{code} is in {first} and in {second}: which one is meant cannot be told")),
        }
    }
    for placed in &out {
        let outline = &files.list[placed.file].1;
        let found = &outline.functions[placed.at];
        check_params(placed.function, found, problems);
        if let (Some(class), false) = (&found.class, found.is_static) {
            let maker = outline.functions.iter().find(|other| other.class.as_ref() == Some(class) && other.name.eq_ignore_ascii_case("__construct"));
            if maker.is_some_and(|maker| maker.params.iter().any(|param| !param.optional)) {
                problems.push(Problem { place: placed.function.name.clone(), why: format!("{} is no static method, and {class} cannot be made without arguments: make the method static", found.full_name()) });
            }
        }
    }
    out
}

/// The files that the server has to load for the functions, in the order to load them, and the autoloader of Composer or WordPress when the
/// site has one.
fn boot_of<'a>(files: &Files<'a>, placed: &[Placed<'a>], problems: &mut Vec<Problem>) -> String {
    let mut lines = vec![
        "<?php".to_string(),
        "// Written by azproxy package: loads the code of the server functions of this site (server_functions of azproxy.json).".to_string(),
        "$root = dirname(__DIR__, 2);".to_string(),
    ];
    let shallowest = |name: &str| files.list.keys().filter(|path| **path == name || path.ends_with(&format!("/{name}"))).min_by_key(|path| path.matches('/').count()).copied();
    if let Some(load) = shallowest("wp-load.php") {
        // WordPress loads its plugins and the theme itself, and the functions with them.
        lines.push("define('WP_USE_THEMES', false);".to_string());
        lines.push("$_SERVER['REQUEST_URI'] ??= '/';".to_string());
        lines.push(format!("require_once $root . '/{load}';"));
        return lines.join("\n") + "\n";
    }
    let autoload = shallowest("vendor/autoload.php");
    if let Some(autoload) = autoload {
        lines.push(format!("require_once $root . '/{autoload}';"));
    }
    let mut order: Vec<&'a str> = Vec::new();
    let mut seen: BTreeSet<&'a str> = BTreeSet::new();
    let own: BTreeSet<&'a str> = placed.iter().map(|placed| placed.file).collect();
    // Depth first: what a file needs is loaded before the file. The second visit of a file takes it into the order.
    let mut pending: Vec<(&'a str, bool)> = own.iter().rev().map(|file| (*file, false)).collect();
    while let Some((file, needs_are_in)) = pending.pop() {
        if needs_are_in {
            order.push(file);
            continue;
        }
        if !seen.insert(file) {
            continue;
        }
        pending.push((file, true));
        let (bytes, outline) = &files.list[file];
        // All of the file: a function of it may call another one of it, and that one needs its own files.
        let uses = outline.uses_without(&|_| false);
        let included: BTreeSet<&str> = files.included(file, bytes).into_iter().map(|(_, file)| file).collect();
        for next in files.needed(&uses).into_iter().rev() {
            // What the file includes itself is there by then, and the autoloader finds the classes of Composer.
            if !seen.contains(next) && !included.contains(next) && !(autoload.is_some() && next.starts_with("vendor/")) {
                pending.push((next, false));
            }
        }
    }
    for file in order {
        if let Some((line, what)) = &files.list[file].1.acts {
            if own.contains(file) {
                let names: Vec<&str> = placed.iter().filter(|placed| placed.file == file).map(|placed| placed.function.name.as_str()).collect();
                problems.push(Problem { place: names.join(", "), why: format!("its code is in {file}, and that file does something when it is loaded ({what}, line {line}): move the function into a file of its own") });
            }
            // A page that happens to have a function of the same name is not loaded.
            continue;
        }
        if file.contains(['\'', '\\']) {
            problems.push(Problem { place: file.to_string(), why: "the name of this file has a quote or a backslash: rename it".to_string() });
            continue;
        }
        lines.push(format!("require_once $root . '/{file}';"));
    }
    lines.join("\n") + "\n"
}

/// The functions that only server functions call: they have no use in the browser, and what they do is nobody's business there.
fn helpers<'a>(files: &Files<'a>, placed: &[Placed<'a>]) -> BTreeSet<(&'a str, usize)> {
    let named: BTreeSet<(&str, usize)> = placed.iter().map(|placed| (placed.file, placed.at)).collect();
    // What the named functions reach by the names of their calls.
    let mut reached: BTreeSet<(&'a str, usize)> = BTreeSet::new();
    let mut names: BTreeSet<String> = BTreeSet::new();
    let mut fresh: Vec<(&str, usize)> = named.iter().copied().collect();
    while let Some((file, at)) = fresh.pop() {
        let outline = &files.list[file].1;
        for name in outline.uses_of(&outline.functions[at]).functions {
            if names.insert(name.clone()) {
                for (path, (_, other)) in &files.list {
                    for (index, function) in other.functions.iter().enumerate() {
                        if function.short() == name && !named.contains(&(*path, index)) && !function.name.starts_with("__") && reached.insert((path, index)) {
                            fresh.push((path, index));
                        }
                    }
                }
            }
        }
    }
    // A name that any other code uses is no helper; what that one calls is none either, until nothing changes.
    loop {
        let mut used: BTreeSet<String> = BTreeSet::new();
        for (path, (_, outline)) in &files.list {
            let out: BTreeSet<usize> = (0..outline.functions.len()).filter(|at| named.contains(&(*path, *at)) || reached.contains(&(*path, *at))).collect();
            let spans: BTreeSet<(usize, usize)> = out.iter().map(|at| outline.functions[*at].body).collect();
            used.extend(outline.uses_without(&|function| spans.contains(&function.body)).functions);
        }
        let before = reached.len();
        reached.retain(|(path, at)| !used.contains(&files.list[path].1.functions[*at].short()));
        if reached.len() == before {
            return reached;
        }
    }
}

/// The names of the variables that hold a secret of the site.
fn asks_for_secret(bytes: &[u8], secrets: &[String]) -> Option<(usize, String)> {
    let text = String::from_utf8_lossy(bytes);
    for (number, line) in text.lines().enumerate() {
        for name in secrets {
            let found = line.match_indices(name.as_str()).any(|(at, _)| {
                let quote = |byte: Option<&u8>| matches!(byte, Some(b'\'' | b'"'));
                let bytes = line.as_bytes();
                at > 0 && quote(bytes.get(at - 1)) && quote(bytes.get(at + name.len()))
            });
            if found {
                return Some((number + 1, name.clone()));
            }
        }
    }
    None
}

/// Splits a site. `files` are its PHP files by their path; `secrets` are the names of its secrets and of the variables that hold one.
/// `browser` says whether pages run in the browser: without it only the file for the server is made.
#[must_use]
pub fn split(files: &BTreeMap<String, Vec<u8>>, functions: &[ServerFunction], secrets: &[String], browser: bool) -> Split {
    let mut out = Split::default();
    let site = Files::read(files);
    let placed = place(&site, functions, &mut out.problems);
    out.boot = boot_of(&site, &placed, &mut out.problems);
    if browser {
        browser_half(&site, &placed, secrets, &mut out);
    }
    out.problems.sort();
    out.problems.dedup();
    out
}

fn browser_half(site: &Files<'_>, placed: &[Placed<'_>], secrets: &[String], out: &mut Split) {
    let helpers = helpers(site, placed);
    // Each file with the changes that put its calls in, and what it still refers to.
    let mut made: BTreeMap<&str, (Vec<((usize, usize), String)>, Uses)> = BTreeMap::new();
    for (path, (_, outline)) in &site.list {
        let mut changes: Vec<((usize, usize), String)> = placed.iter().filter(|placed| placed.file == *path).map(|placed| (outline.functions[placed.at].body, stub(placed.function, &outline.functions[placed.at]))).collect();
        for (_, at) in helpers.iter().filter(|(file, _)| file == path) {
            let function = &outline.functions[*at];
            changes.push((function.body, format!(" throw new \\Error('{} runs on the server only'); ", function.full_name().replace('\\', "\\\\"))));
        }
        let spans: BTreeSet<(usize, usize)> = changes.iter().map(|(span, _)| *span).collect();
        let uses = outline.uses_without(&|function| spans.contains(&function.body));
        made.insert(path, (changes, uses));
    }
    // The pages are the files that do something. A file comes with them when they use what it defines, and an included one also when it
    // does something itself or defines nothing (settings).
    let mut wanted: BTreeSet<&str> = site.list.iter().filter(|(path, (_, outline))| outline.acts.is_some() && !path.starts_with("vendor/") && !path.contains("/vendor/")).map(|(path, _)| *path).collect();
    let mut fresh: Vec<&str> = wanted.iter().copied().collect();
    while let Some(path) = fresh.pop() {
        let included = site.included(path, site.list[path].0).into_iter().filter(|(_, file)| {
            let outline = &site.list[file].1;
            outline.acts.is_some() || (outline.functions.is_empty() && outline.classes.is_empty())
        });
        for next in site.needed(&made[path].1).into_iter().chain(included.map(|(_, file)| file)) {
            if wanted.insert(next) {
                fresh.push(next);
            }
        }
    }
    let mut texts: BTreeMap<&str, Vec<u8>> = BTreeMap::new();
    for path in &wanted {
        let (bytes, outline) = &site.list[path];
        let mut changes = std::mem::take(&mut made.entry(*path).or_default().0);
        // The include of a file that stays on the server goes: the browser would not find it.
        let mut statements = outline.include_statements();
        for (line, file) in site.included(path, bytes) {
            if let Some(at) = statements.iter().position(|(at, _)| *at == line) {
                let (_, span) = statements.remove(at);
                if !wanted.contains(file) {
                    changes.push((span, String::new()));
                }
            }
        }
        changes.sort();
        let mut text = Vec::with_capacity(bytes.len());
        let mut from = 0;
        for ((start, end), new) in changes.into_iter().filter(|((start, end), _)| start <= end) {
            if start < from {
                continue;
            }
            text.extend_from_slice(&bytes[from..start]);
            text.extend_from_slice(new.as_bytes());
            from = end;
        }
        text.extend_from_slice(&bytes[from..]);
        texts.insert(path, text);
    }
    for path in &wanted {
        let (text, uses) = (&texts[path], &made[path].1);
        let place = |line: usize| if line == 0 { (*path).to_string() } else { format!("{path}:{line}") };
        for finding in scan_file(path, text, DEFAULT_SCAN).into_iter().filter(|finding| finding.class == Class::Live) {
            out.problems.push(Problem { place: place(finding.line), why: format!("a secret ({}) is in a file that goes to the browser", finding.kind) });
        }
        if let Some((line, name)) = asks_for_secret(text, secrets) {
            out.problems.push(Problem { place: place(line), why: format!("it asks for {name}, a secret of the site, and goes to the browser: put the code that needs it into a server function") });
        }
        if let Some(kit) = uses.full.iter().find(|name| SERVER_KITS.iter().any(|kit| name.starts_with(kit))) {
            out.problems.push(Problem { place: (*path).to_string(), why: format!("it uses {kit}, which works with a secret, and goes to the browser: put the code that needs it into a server function") });
        }
    }
    let left: Vec<&str> = site.list.keys().filter(|path| !wanted.contains(**path)).copied().collect();
    if !left.is_empty() {
        out.notes.push(format!("{} of {} PHP files are not needed in the browser and stay on the server", left.len(), site.list.len()));
    }
    for (path, at) in &helpers {
        if wanted.contains(path) {
            out.notes.push(format!("{path}: {} is called by server functions only and is empty in the browser", site.list[path].1.functions[*at].full_name()));
        }
    }
    out.browser = texts.into_iter().map(|(path, text)| (path.to_string(), text)).collect();
}

#[cfg(test)]
#[path = "split_test.rs"]
mod tests;
