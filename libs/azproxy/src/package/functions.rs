//! The server functions of a folder that is packaged ([`crate::packager::package_folder`]): the PHP files are read, the file that loads the
//! functions is made for the package, and for a site whose pages run in the browser the browser's half is written into `.azproxy/browser/`.
//!
//! The functions may be in a WebAssembly program that the site brings instead ([`variables`]). It is packaged as it is, and a variable that it
//! asks for and that no function has in its `env` is named: a call that needs it would fail.
//!
//! A function that has to stay on the server and is in no entry of `server_functions` is proposed: the entry is written into `azproxy.json`
//! with the reason under the key `proposed`, and the packaging stops there. A person reads it, corrects it and removes the key; nothing is
//! trusted before that.

use std::{collections::BTreeMap, fs, path::Path};

use azdrive_cli::tools::exit::{self, Failure};
use azlin_sdt::{
    jsontree::{self, Member, Node, Spot},
    pack::FUNCTIONS_BOOT,
    sitefile,
    sitemeta::SiteMeta,
    sitemeta_web::{CodeProgram, Runs, ServerFunction, MODULE_MOST_BYTES},
};

use crate::repofolder::{Readers, RepoFolder};

use super::{
    propose::{propose, Proposal},
    split::{split, Problem},
    walk::OUT_DIR,
};

mod variables;

/// The most PHP files of a site, the most bytes of one, and of all together.
const MOST_FILES: usize = 50_000;
const MOST_FILE_BYTES: u64 = 4 * 1024 * 1024;
const MOST_BYTES: u64 = 512 * 1024 * 1024;
const MOST_DEPTH: usize = 40;
/// The most sentences of a refusal.
const MOST_SHOWN: usize = 20;
/// The folder below [`OUT_DIR`] with the browser's half.
static BROWSER: &str = "browser";

/// What the packager adds to the file and says.
#[derive(Debug, Default)]
pub struct Halves {
    /// The files for the proxy, by their path in the site.
    pub own: Vec<(String, Vec<u8>)>,
    pub notes: Vec<String>,
}

fn refuse(text: String) -> Failure {
    Failure::new(exit::REFUSED, "pkg-server-functions", text)
}

fn io(path: &Path, error: &std::io::Error) -> Failure {
    Failure::io(&path.display().to_string(), error)
}

/// The PHP files below `root`, by their path from it. Folders that begin with a dot and `node_modules` hold none; a link is not followed.
fn php_files(root: &Path) -> Result<BTreeMap<String, Vec<u8>>, Failure> {
    let mut out = BTreeMap::new();
    let mut bytes = 0u64;
    let mut pending = vec![(root.to_path_buf(), String::new(), 0usize)];
    while let Some((folder, prefix, depth)) = pending.pop() {
        for entry in fs::read_dir(&folder).map_err(|error| io(&folder, &error))? {
            let entry = entry.map_err(|error| io(&folder, &error))?;
            let Ok(name) = entry.file_name().into_string() else { continue };
            let kind = entry.file_type().map_err(|error| io(&entry.path(), &error))?;
            let path = format!("{prefix}{name}");
            if kind.is_dir() {
                if !name.starts_with('.') && name != "node_modules" && depth < MOST_DEPTH {
                    pending.push((entry.path(), format!("{path}/"), depth + 1));
                }
                continue;
            }
            let is_php = [".php", ".inc", ".phtml", ".module"].iter().any(|ending| name.to_ascii_lowercase().ends_with(ending));
            if !kind.is_file() || !is_php {
                continue;
            }
            let size = entry.metadata().map_err(|error| io(&entry.path(), &error))?.len();
            bytes += size;
            if size > MOST_FILE_BYTES || out.len() >= MOST_FILES || bytes > MOST_BYTES {
                return Err(refuse(format!("{path}: the code of this site is too large to be split (at most {MOST_FILES} PHP files, 4 MB each)")));
            }
            out.insert(path, fs::read(entry.path()).map_err(|error| io(&entry.path(), &error))?);
        }
    }
    Ok(out)
}

/// The names under which the code finds a secret of the site: the secrets, and the variables that hold one, of the app and of a function of the
/// site's own program. The password of the database is none in the browser: the line of a page knows no password.
fn secret_names(meta: &SiteMeta) -> Vec<String> {
    let of_run = meta.run.iter().flat_map(|run| &run.secrets).cloned();
    let variables = meta.run.iter().map(|run| &run.env).chain(meta.web.functions.iter().map(|function| &function.env)).flatten();
    let variables = variables.filter(|(_, value)| value.contains("${secret:")).map(|(name, _)| name.clone());
    let mut names: Vec<String> = of_run.chain(meta.web.secrets()).chain(variables).filter(|name| !["DB_PASSWORD", "DATABASE_URL", "MYSQL_PASSWORD"].contains(&name.as_str())).collect();
    names.sort();
    names.dedup();
    names
}

fn sentence(problems: &[Problem]) -> String {
    let mut lines: Vec<String> = problems.iter().take(MOST_SHOWN).map(ToString::to_string).collect();
    if problems.len() > MOST_SHOWN {
        lines.push(format!("and {} more", problems.len() - MOST_SHOWN));
    }
    lines.join("\n  ")
}

/// `azproxy.json` with entries added at the end of `server_functions`; the rest stays as the person wrote it, in the same order.
fn with_entries(text: &str, proposals: &[Proposal]) -> Result<String, Failure> {
    let unread = || refuse(format!("{} cannot be read again", sitefile::FILE));
    let mut tree = jsontree::parse(text).map_err(|_| unread())?;
    let Node::Obj(members) = &mut tree.node else { return Err(unread()) };
    let rows: Vec<Spot> = proposals.iter().map(|proposal| jsontree::parse(&proposal.row.to_string())).collect::<Result<_, _>>().map_err(|_| unread())?;
    match members.iter_mut().find(|member| member.key == "server_functions") {
        Some(Member { value: Spot { node: Node::Arr(list), .. }, .. }) => list.extend(rows),
        Some(_) => return Err(unread()),
        None => {
            // After `site` (and `pages`, when it is there), where a person looks for it.
            let at = members.iter().rposition(|member| ["site", "package", "pages"].contains(&member.key.as_str())).map_or(members.len(), |at| at + 1);
            members.insert(at, Member { key: "server_functions".to_string(), at: 0, value: Spot { at: 0, node: Node::Arr(rows) } });
        }
    }
    let mut text = jsontree::pretty(&tree.node);
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(text)
}

/// Looks at the server functions of the site in `folder`, whose `azproxy.json` was read as `meta`.
///
/// # Errors
///
/// A refusal (2) that names what is wrong with the functions, or that entries were proposed and wait for a person; (74) for the disk.
pub fn prepare(folder: &Path, meta: &SiteMeta) -> Result<Halves, Failure> {
    let root = if meta.package.root == "." { folder.to_path_buf() } else { folder.join(&meta.package.root) };
    // The ones whose code is PHP, and what is to be said about a program of the site.
    let (functions, notes): (&[ServerFunction], Vec<String>) = match meta.web.program() {
        None | Some(CodeProgram::Php) => (&meta.web.functions, Vec::new()),
        Some(CodeProgram::Module(file)) => (&[], missing_variables(&root, file, &meta.web.functions)?),
    };
    let browser = meta.web.php.as_ref().is_some_and(|php| php.runs == Runs::Browser || meta.web.pages.iter().any(|page| page.runs == Some(Runs::Browser)));
    if functions.is_empty() && !browser {
        return Ok(Halves { own: Vec::new(), notes });
    }
    let waiting: Vec<&str> = meta.web.functions.iter().filter(|function| function.proposed.is_some()).map(|function| function.name.as_str()).collect();
    if !waiting.is_empty() {
        return Err(refuse(format!("{} in server_functions of {} wait for you ({}): read each entry, correct its input, output and reach, then remove its line \"proposed\", or the whole entry", waiting.len(), sitefile::FILE, waiting.join(", "))));
    }
    let files = php_files(&root)?;
    let secrets = secret_names(meta);
    if browser {
        let proposals = propose(&files, functions, &secrets);
        if let (false, Some(CodeProgram::Module(file))) = (proposals.is_empty(), meta.web.program()) {
            // One program has all functions of a site, so an entry for one of PHP would be refused at the next run.
            let list: Vec<String> = proposals.iter().take(MOST_SHOWN).map(|proposal| format!("{}: {}", proposal.name, proposal.because)).collect();
            return Err(refuse(format!("{} functions of the PHP of this site have to stay on the server, and its server functions are in {file}: write them there and call them from the page:\n  {}", proposals.len(), list.join("\n  "))));
        }
        if !proposals.is_empty() {
            let site = RepoFolder::open(folder)?;
            let list: Vec<String> = proposals.iter().take(MOST_SHOWN).map(|proposal| format!("{}: {}", proposal.name, proposal.because)).collect();
            if let Some(text) = site.text(sitefile::FILE)? {
                site.write(sitefile::FILE, with_entries(&text, &proposals)?.as_bytes(), Readers::Everybody)?;
            }
            return Err(refuse(format!(
                "{} functions have to stay on the server and are in no entry of server_functions. They were added to {} as proposals: read each one, correct its input, output and reach, and remove its line \"proposed\":\n  {}",
                proposals.len(),
                site.path_of(sitefile::FILE).display(),
                list.join("\n  ")
            )));
        }
    }
    let made = split(&files, functions, &secrets, browser);
    if !made.problems.is_empty() {
        return Err(refuse(format!("the server functions of this site cannot be packaged:\n  {}", sentence(&made.problems))));
    }
    if browser {
        write_browser(folder, &made.browser)?;
    }
    let own = if functions.is_empty() { Vec::new() } else { vec![(FUNCTIONS_BOOT.to_string(), made.boot.into_bytes())] };
    Ok(Halves { own, notes: notes.into_iter().chain(made.notes).collect() })
}

/// A sentence for each variable that the program `file` of the site asks for and that none of its `functions` has. Nothing is said about a file that is
/// not there or that is none that can run: the packager refuses it with its reason.
fn missing_variables(root: &Path, file: &str, functions: &[ServerFunction]) -> Result<Vec<String>, Failure> {
    let path = root.join(file.strip_prefix("files/").unwrap_or(file));
    let is_small = fs::symlink_metadata(&path).is_ok_and(|entry| entry.is_file() && entry.len() <= MODULE_MOST_BYTES);
    if !is_small {
        return Ok(Vec::new());
    }
    let bytes = fs::read(&path).map_err(|error| io(&path, &error))?;
    let has = |name: &str| functions.iter().any(|function| function.env.iter().any(|(own, _)| own == name));
    Ok(variables::asked_for(&bytes).into_iter().filter(|name| !has(name)).map(|name| format!("{file} asks for the variable {name}, and no function has it in its env in {}: a call that needs it fails", sitefile::FILE)).collect())
}

/// Writes the browser's half anew. The folder is this program's own: it is made here and nothing else is in it.
fn write_browser(folder: &Path, files: &BTreeMap<String, Vec<u8>>) -> Result<(), Failure> {
    let out = RepoFolder::open(folder)?.folder(OUT_DIR)?;
    out.clear(BROWSER)?;
    files.iter().try_for_each(|(path, bytes)| out.write(&format!("{BROWSER}/{path}"), bytes, Readers::Everybody))
}

#[cfg(test)]
#[path = "functions_test.rs"]
mod tests;
