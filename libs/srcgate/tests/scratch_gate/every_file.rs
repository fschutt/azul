//! Third rule: no two tests share a folder or a port. Read in every Rust file of the tree, tests as well (this is about tests):
//!
//! - `temp-dir`: `env::temp_dir`. A test takes `azul_testroom::Room` (or `azul_storage::testing::TempDir`), shipped code `Scratch`,
//!   and in azul-layout and azul-dll `own_folder::NewFolder`.
//! - `freed-port`: a listener that is bound to be asked for its port and is gone in the same expression,
//!   `TcpListener::bind(..).unwrap().local_addr()`. The port belongs to whoever binds next. A closed port is
//!   `azul_testroom::closed_address`, a port for a program that has to be told one comes from `azul_testroom::on_free_port`.
//! - `fixed-port`: a bind to a port written out, `bind("127.0.0.1:8080")`. The second run on the computer fails.
//!
//! What was there when the rule came stands in `scratch_left.txt`: rule, count, file. The counts are exact and only go down.
//! It does not see a listener that has a name and is dropped later, nor a port that comes from a constant.

use std::{
    collections::BTreeMap,
    fs,
    path::Path,
};

use azul_srcgate::{lex::Tok, locate, Located};

use super::temp_dir_reads;

/// The files that make the folders of all others. `own_folder.rs` is the one of azul-layout, which does not know azlin-storage: its
/// `NewFolder` has a random name and the mode 0700.
const HOMES: &[&str] = &["layout/src/own_folder.rs", "libs/testroom/src/lib.rs", "libs/storage/src/scratch.rs", "libs/storage/src/testing.rs"];

const LEFT: &str = include_str!("scratch_left.txt");

type Counts = BTreeMap<(String, String), Vec<usize>>;

/// The end of the group that opens at `open`: the place of its closing bracket.
fn closing(t: &[Located], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (i, x) in t.iter().enumerate().skip(open) {
        match x.tok {
            Tok::Punct('(' | '[' | '{') => depth += 1,
            Tok::Punct(')' | ']' | '}') => depth -= 1,
            Tok::Punct(_) | Tok::Ident(_) | Tok::Str(_) => {}
        }
        if depth == 0 {
            return Some(i);
        }
    }
    None
}

/// Every `..::bind(`: the line, the place of its `(` and of its `)`.
fn binds(t: &[Located]) -> Vec<(usize, usize, usize)> {
    let mut found = Vec::new();
    for i in 1..t.len().saturating_sub(1) {
        if t[i].tok.is_ident("bind") && t[i - 1].tok.is_punct(':') && t[i + 1].tok.is_punct('(') {
            found.extend(closing(t, i + 1).map(|end| (t[i].line, i + 1, end)));
        }
    }
    found
}

fn freed_ports(t: &[Located]) -> Vec<usize> {
    let mut lines = Vec::new();
    for (line, _, end) in binds(t) {
        let mut at = end + 1;
        // `.unwrap()`, `.expect("..")`, `?`, one after the other
        loop {
            if t.get(at).is_some_and(|x| x.tok.is_punct('?')) {
                at += 1;
                continue;
            }
            if !t.get(at).is_some_and(|x| x.tok.is_punct('.')) {
                break;
            }
            if t.get(at + 1).is_some_and(|x| x.tok.is_ident("local_addr")) {
                lines.push(line);
                break;
            }
            let Some(end) = t.get(at + 2).filter(|x| x.tok.is_punct('(')).and_then(|_| closing(t, at + 2)) else {
                break;
            };
            at = end + 1;
        }
    }
    lines
}

fn fixed_ports(t: &[Located]) -> Vec<usize> {
    let port = |text: &str| text.parse::<u16>().is_ok_and(|p| p != 0);
    let mut lines = Vec::new();
    for (line, open, end) in binds(t) {
        let text = t[open..end].iter().any(|x| matches!(&x.tok, Tok::Str(s) if s.rsplit_once(':').is_some_and(|(_, p)| port(p))));
        // `("127.0.0.1", 8080)`: a number after the last comma
        let last = t[open..end].iter().rposition(|x| x.tok.is_punct(',')).map(|k| open + k + 1);
        let number = last.is_some_and(|k| t[k].tok.ident().is_some_and(port) && t.get(k + 1).is_some_and(|x| x.tok.is_punct(')')));
        if text || number {
            lines.push(line);
        }
    }
    lines
}

const RULES: [(&str, fn(&[Located]) -> Vec<usize>); 3] = [("temp-dir", temp_dir_reads), ("freed-port", freed_ports), ("fixed-port", fixed_ports)];

/// Every `.rs` file below `dir`, without what a build makes and what others wrote.
fn read(base: &Path, dir: &Path, counts: &mut Counts, files: &mut usize) {
    for entry in fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
        let entry = entry.unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
        let (path, name) = (entry.path(), entry.file_name().to_string_lossy().to_string());
        let kind = entry.file_type().unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        if kind.is_dir() {
            // CACHEDIR.TAG: cargo puts it into its target folder, whatever the name of that is
            let left_out = name.starts_with('.') || ["target", "node_modules", "third_party"].contains(&name.as_str()) || path.join("CACHEDIR.TAG").exists();
            if !left_out {
                read(base, &path, counts, files);
            }
        } else if kind.is_file() && name.ends_with(".rs") {
            let rel = path.strip_prefix(base).unwrap_or(&path).to_string_lossy().replace('\\', "/");
            if HOMES.contains(&rel.as_str()) {
                continue;
            }
            let bytes = fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            let tokens = locate(&String::from_utf8_lossy(&bytes));
            *files += 1;
            for (rule, find) in RULES {
                let lines = find(&tokens);
                if !lines.is_empty() {
                    counts.insert((rel.clone(), rule.to_string()), lines);
                }
            }
        }
    }
}

fn listed(text: &str) -> BTreeMap<(String, String), usize> {
    let mut out = BTreeMap::new();
    for line in text.lines().filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let words: Vec<&str> = line.split_whitespace().collect();
        let [rule, count, file] = words[..] else { panic!("scratch_left.txt: {line:?} is no `rule count file`") };
        let count = count.parse().unwrap_or_else(|_| panic!("scratch_left.txt: {line:?} has no count"));
        let twice = out.insert((file.to_string(), rule.to_string()), count);
        assert!(twice.is_none(), "scratch_left.txt: {file} stands there twice for {rule}");
    }
    out
}

/// What is wrong, each with what to do.
fn judge(found: &Counts, listed: &BTreeMap<(String, String), usize>) -> Vec<String> {
    let mut wrong = Vec::new();
    for ((file, rule), lines) in found {
        let left = listed.get(&(file.clone(), rule.clone())).copied().unwrap_or(0);
        if lines.len() > left {
            wrong.push(format!("{file}: {rule} at the lines {lines:?}, {left} may be there. Take azul_testroom::Room, closed_address or on_free_port"));
        }
    }
    for ((file, rule), left) in listed {
        let now = found.get(&(file.clone(), rule.clone())).map_or(0, Vec::len);
        if now < *left {
            wrong.push(format!("scratch_left.txt: `{rule} {left} {file}` is {now} now: write that down (0: take the line out)"));
        }
    }
    wrong
}

#[test]
fn no_new_test_shares_a_folder_or_a_port() {
    let base = azul_srcgate::workspace();
    let (mut found, mut files) = (Counts::new(), 0);
    read(&base, &base, &mut found, &mut files);
    assert!(files > 2000, "only {files} files were read: this is not the whole tree");
    let wrong = judge(&found, &listed(LEFT));
    assert!(wrong.is_empty(), "{} things:\n{}", wrong.len(), wrong.join("\n"));
}

fn lines(find: fn(&[Located]) -> Vec<usize>, text: &str) -> Vec<usize> {
    find(&locate(text))
}

#[test]
fn a_port_that_is_given_back_at_once_is_found_and_a_listener_that_stays_is_not() {
    for text in [
        "let p = TcpListener::bind(\"127.0.0.1:0\").unwrap().local_addr().unwrap().port();",
        "fn f() -> io::Result<u16> { Ok(std::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?.local_addr()?.port()) }",
        "#[test]\nfn t() { TcpListener::bind(any())\n.expect(\"a port\")\n.local_addr(); }",
    ] {
        assert_eq!(lines(freed_ports, text).len(), 1, "{text}");
    }
    for text in [
        "let l = TcpListener::bind(\"127.0.0.1:0\").unwrap(); let p = l.local_addr().unwrap().port();",
        "let l = TcpListener::bind(\"127.0.0.1:0\").unwrap(); // bind(x).local_addr()",
        "let text = \"TcpListener::bind(x).unwrap().local_addr()\";",
        "query.bind(x).local_addr();",
    ] {
        assert!(lines(freed_ports, text).is_empty(), "{text}");
    }
}

#[test]
fn a_port_that_is_written_out_is_found_and_port_zero_is_not() {
    for text in ["TcpListener::bind(\"127.0.0.1:8080\")", "UdpSocket::bind((\"0.0.0.0\", 47317))", "TcpListener::bind((Ipv4Addr::LOCALHOST, 9000)).unwrap()"] {
        assert_eq!(lines(fixed_ports, text), [1], "{text}");
    }
    for text in ["TcpListener::bind(\"127.0.0.1:0\")", "TcpListener::bind((\"127.0.0.1\", 0))", "TcpListener::bind((HOST, port))", "TcpStream::connect(\"127.0.0.1:8080\")", "UnixListener::bind(\"/run/a.sock\")"] {
        assert!(lines(fixed_ports, text).is_empty(), "{text}");
    }
}

#[test]
fn more_than_the_list_says_is_wrong_and_less_as_well() {
    let found = Counts::from([(("a.rs".into(), "temp-dir".into()), vec![3, 9]), (("b.rs".into(), "temp-dir".into()), vec![1])]);
    assert!(judge(&found, &listed("temp-dir 2 a.rs\ntemp-dir 1 b.rs\n")).is_empty());
    let new = judge(&found, &listed("temp-dir 1 a.rs\ntemp-dir 1 b.rs\n"));
    assert!(new.len() == 1 && new[0].starts_with("a.rs: temp-dir at the lines [3, 9], 1 may be there"), "{new:?}");
    let fewer = judge(&found, &listed("temp-dir 2 a.rs\ntemp-dir 3 b.rs\nfixed-port 1 gone.rs\n"));
    assert_eq!(fewer.len(), 2, "{fewer:?}");
}
