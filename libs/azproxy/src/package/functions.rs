//! The server functions of a folder that is packaged ([`crate::packager::package_folder`]): the PHP files are read, the file that loads the
//! functions is made for the package, and for a site whose pages run in the browser the browser's half is written into `.azproxy/browser/`.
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
    sitemeta_web::Runs,
};

use super::{
    propose::{propose, Proposal},
    split::{split, Problem},
    walk::OUT_DIR,
};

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

/// The names under which the code finds a secret of the site: the secrets, and the variables that hold one. The password of the database is
/// none in the browser: the line of a page knows no password.
fn secret_names(meta: &SiteMeta) -> Vec<String> {
    let Some(run) = &meta.run else { return Vec::new() };
    let variables = run.env.iter().filter(|(_, value)| value.contains("${secret:")).map(|(name, _)| name);
    let mut names: Vec<String> = run.secrets.iter().chain(variables).filter(|name| !["DB_PASSWORD", "DATABASE_URL", "MYSQL_PASSWORD"].contains(&name.as_str())).cloned().collect();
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
///
/// `reads_have_rules`: a page that needs more than the approved reads is made by the server as a whole. So a site that names no server functions
/// needs none.
pub fn prepare(folder: &Path, meta: &SiteMeta, reads_have_rules: bool) -> Result<Halves, Failure> {
    let Some(php) = &meta.web.php else { return Ok(Halves::default()) };
    let browser = php.runs == Runs::Browser || meta.web.pages.iter().any(|page| page.runs == Some(Runs::Browser));
    if meta.web.functions.is_empty() && !browser {
        return Ok(Halves::default());
    }
    let waiting: Vec<&str> = meta.web.functions.iter().filter(|function| function.proposed.is_some()).map(|function| function.name.as_str()).collect();
    if !waiting.is_empty() {
        return Err(refuse(format!("{} in server_functions of {} wait for you ({}): read each entry, correct its input, output and reach, then remove its line \"proposed\", or the whole entry", waiting.len(), sitefile::FILE, waiting.join(", "))));
    }
    if reads_have_rules && meta.web.functions.is_empty() {
        return Ok(Halves::default());
    }
    let root = if meta.package.root == "." { folder.to_path_buf() } else { folder.join(&meta.package.root) };
    let files = php_files(&root)?;
    let secrets = secret_names(meta);
    if browser {
        let proposals = propose(&files, &meta.web.functions, &secrets);
        if !proposals.is_empty() {
            let path = folder.join(sitefile::FILE);
            let list: Vec<String> = proposals.iter().take(MOST_SHOWN).map(|proposal| format!("{}: {}", proposal.name, proposal.because)).collect();
            if path.is_file() {
                let text = fs::read_to_string(&path).map_err(|error| io(&path, &error))?;
                let new = with_entries(&text, &proposals)?;
                azdrive_cli::tools::perm::write_file(&path, new.as_bytes(), 0o644, true)?;
            }
            return Err(refuse(format!(
                "{} functions have to stay on the server and are in no entry of server_functions. They were added to {} as proposals: read each one, correct its input, output and reach, and remove its line \"proposed\":\n  {}",
                proposals.len(),
                path.display(),
                list.join("\n  ")
            )));
        }
    }
    let made = split(&files, &meta.web.functions, &secrets, browser);
    if !made.problems.is_empty() {
        return Err(refuse(format!("the server functions of this site cannot be packaged:\n  {}", sentence(&made.problems))));
    }
    if browser {
        write_browser(folder, &made.browser)?;
    }
    let own = if meta.web.functions.is_empty() { Vec::new() } else { vec![(FUNCTIONS_BOOT.to_string(), made.boot.into_bytes())] };
    Ok(Halves { own, notes: made.notes })
}

/// Writes the browser's half anew. The folder is this program's own: it is made here and nothing else is in it.
fn write_browser(folder: &Path, files: &BTreeMap<String, Vec<u8>>) -> Result<(), Failure> {
    let target = folder.join(OUT_DIR).join(BROWSER);
    match fs::symlink_metadata(&target) {
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(&target).map_err(|error| io(&target, &error))?,
        Ok(_) => return Err(refuse(format!("{} is no folder: remove it", target.display()))),
        Err(_) => {}
    }
    for (path, bytes) in files {
        let file = target.join(path);
        if let Some(parent) = file.parent() {
            fs::create_dir_all(parent).map_err(|error| io(parent, &error))?;
        }
        fs::write(&file, bytes).map_err(|error| io(&file, &error))?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "functions_test.rs"]
mod tests;
