//! The narrowing of facade imports reads the names of a module as a set when the use is qualified. The result is the text the walk over
//! the list of names gives (kept below, as it was), for files that use a facade qualified, unqualified, not at all and as a re-export.

use super::*;

// The function as it was before the sets: for every name of every member it formats `Q.name` and looks it up.
fn narrow_facade_imports_by_list(files: &mut [HsFile], facades: &[(&str, Vec<String>)]) {
    use std::collections::{BTreeMap, BTreeSet};
    let by_module: BTreeMap<String, Vec<String>> = files
        .iter()
        .map(|f| (f.module.clone(), module_scope_names(&f.src)))
        .collect();
    let facade_names: BTreeSet<&str> = facades.iter().map(|(f, _)| *f).collect();
    for file in files.iter_mut() {
        if facade_names.contains(file.module.as_str()) {
            continue;
        }
        let tokens: BTreeSet<&str> = file
            .src
            .split(|c: char| !(is_haskell_ident_char(c) || c == '.'))
            .filter(|t| !t.is_empty())
            .collect();
        // A facade a module re-exports (`module Azul.Internal.Handles` in
        // `Azul`'s export list) must stay imported whole.
        let mut facade_reexported = Vec::with_capacity(facades.len());
        let mut facade_import_strs = Vec::with_capacity(facades.len());
        let mut facade_import_qualified_strs = Vec::with_capacity(facades.len());
        for (facade, _) in facades.iter() {
            let mod_facade = format!("module {facade}");
            let is_reexported = file.src.lines().any(|l| {
                l.trim_start().trim_start_matches(['(', ',']).trim() == mod_facade
            });
            facade_reexported.push(is_reexported);
            facade_import_strs.push(format!("import {facade}"));
            facade_import_qualified_strs.push(format!("import qualified {facade} as "));
        }
        let mut out = String::with_capacity(file.src.len());
        for line in file.src.lines() {
            let rewritten = facades.iter().enumerate().find_map(|(i, (_facade, members))| {
                if facade_reexported[i] {
                    return None;
                }
                let t = line.trim();
                let qualifier = if t == facade_import_strs[i] {
                    None
                } else if let Some(q) = t
                    .strip_prefix(&facade_import_qualified_strs[i])
                    .filter(|q| !q.contains(' '))
                {
                    Some(q)
                } else {
                    return None;
                };
                let used = |m: &String| {
                    by_module.get(m).is_some_and(|names| {
                        names.iter().any(|n| match qualifier {
                            Some(q) => tokens.contains(format!("{q}.{n}").as_str()),
                            None => tokens.contains(n.as_str()),
                        })
                    })
                };
                let lines: Vec<String> = members
                    .iter()
                    .filter(|m| **m != file.module && used(m))
                    .map(|m| match qualifier {
                        Some(q) => format!("import qualified {m} as {q}"),
                        None => format!("import {m}"),
                    })
                    .collect();
                Some(lines)
            });
            match rewritten {
                Some(lines) => {
                    for l in lines {
                        out.push_str(&l);
                        out.push('\n');
                    }
                }
                None => {
                    out.push_str(line);
                    out.push('\n');
                }
            }
        }
        file.src = out;
    }
}

fn file(module: &str, src: &str) -> HsFile {
    HsFile { module: module.to_string(), src: src.to_string() }
}

fn files() -> Vec<HsFile> {
    vec![
        file("Azul.Internal.A", "module Azul.Internal.A where\nimport Azul.Internal.Handles\ndata Foo = Foo\nfooMake :: Int\nfooMake = 1\n"),
        file("Azul.Internal.B", "module Azul.Internal.B where\nbarRun :: Int\nbarRun = 2\ndata Bar = Bar Int\n"),
        file("Azul.Internal.C", "module Azul.Internal.C where\ncarRun :: Int\ncarRun = 3\n"),
        file("Azul.Internal.Handles", "module Azul.Internal.Handles (module Azul.Internal.A, module Azul.Internal.B) where\nimport Azul.Internal.A\nimport Azul.Internal.B\n"),
        file("User.One", "module User.One where\nimport qualified Azul.Internal.Handles as H\nx = H.fooMake + H.Foo\n"),
        file("User.Two", "module User.Two where\nimport Azul.Internal.Handles\ny = barRun\n"),
        file("User.Three", "module User.Three where\nimport qualified Azul.Internal.Handles as H\nimport Azul.Internal.Handles\nz = 1\n"),
        file("User.Four", "module User.Four\n  ( module Azul.Internal.Handles\n  ) where\nimport Azul.Internal.Handles\n"),
        file("User.Five", "module User.Five where\nimport qualified Azul.Internal.Handles as Q\nw = Q.barRun + Q.Bar 1 + H.fooMake + Q.nothingHere + Q.carRun\n"),
        file("User.Six", "module User.Six where\nimport qualified Azul.Internal.Handles as H.Deep\nv = H.Deep.fooMake\n"),
        file("User.Seven", "module User.Seven (module Azul.Internal.Handles) where\nimport Azul.Internal.Handles\n"),
    ]
}

fn facades() -> Vec<(&'static str, Vec<String>)> {
    vec![("Azul.Internal.Handles", vec!["Azul.Internal.A".to_string(), "Azul.Internal.B".to_string(), "Azul.Internal.C".to_string()])]
}

fn sources(files: &[HsFile]) -> Vec<(String, String)> {
    files.iter().map(|f| (f.module.clone(), f.src.clone())).collect()
}

#[test]
fn the_narrowed_imports_are_those_of_the_walk_over_the_list_of_names() {
    let mut by_set = files();
    narrow_facade_imports(&mut by_set, &facades());
    let mut by_list = files();
    narrow_facade_imports_by_list(&mut by_list, &facades());
    assert_eq!(sources(&by_set), sources(&by_list));
}

#[test]
fn a_qualified_import_keeps_the_members_whose_names_the_file_uses_after_the_qualifier() {
    let mut narrowed = files();
    narrow_facade_imports(&mut narrowed, &facades());
    let src = |module: &str| narrowed.iter().find(|f| f.module == module).map(|f| f.src.clone()).unwrap_or_default();
    assert_eq!(src("User.One"), "module User.One where\nimport qualified Azul.Internal.A as H\nx = H.fooMake + H.Foo\n");
    assert_eq!(src("User.Two"), "module User.Two where\nimport Azul.Internal.B\ny = barRun\n");
    assert_eq!(src("User.Three"), "module User.Three where\nz = 1\n");
    // An export list with `module Azul.Internal.Handles` on a line of its own keeps the whole import; the same words inside the first line are no re-export.
    assert_eq!(src("User.Four"), "module User.Four\n  ( module Azul.Internal.Handles\n  ) where\nimport Azul.Internal.Handles\n");
    assert_eq!(src("User.Seven"), "module User.Seven (module Azul.Internal.Handles) where\n");
    assert_eq!(
        src("User.Five"),
        "module User.Five where\nimport qualified Azul.Internal.B as Q\nimport qualified Azul.Internal.C as Q\nw = Q.barRun + Q.Bar 1 + H.fooMake + Q.nothingHere + Q.carRun\n"
    );
    assert_eq!(src("User.Six"), "module User.Six where\nimport qualified Azul.Internal.A as H.Deep\nv = H.Deep.fooMake\n");
    assert_eq!(src("Azul.Internal.A"), "module Azul.Internal.A where\ndata Foo = Foo\nfooMake :: Int\nfooMake = 1\n");
}
