//! The flow diagrams of the product docs pages.
//!
//! A docs page (`/ci/docs`, `/pages/proxy/docs`, `/storage/docs`, `/sdk/docs`, `/workspace/docs`) may show
//! how a task flows: from a repository to a server, from a push to a runner. Each diagram is a hand-written
//! SVG file in a folder `flow/` next to the Markdown file of its page (`doc/ci_docs/flow/run.svg`). The build
//! copies every SVG file of these folders to `/docs-flow/<group>/<file>`, and the Markdown names it there:
//! `![What it shows](/docs-flow/ci/run.svg)`. The files use the light colours and the system fonts of the
//! site, and hold no script and no outside address.

use std::path::Path;

/// The folders of the docs files under `doc/`, with the group of each in the address of its diagrams.
pub static DIRS: &[(&str, &str)] = &[
    ("ci_docs", "ci"),
    ("pages_docs", "pages"),
    ("storage_pages", "storage"),
    ("sync_sdk", "sdk"),
    ("workspace_docs", "workspace"),
];

/// The folder of the diagrams next to a docs file.
pub const FLOW_DIR: &str = "flow";

/// The folder of the site the diagrams are copied to.
pub const URL_DIR: &str = "docs-flow";

/// The JSON schemas that a file of a user names in its `$schema`: the file of the checkout and its address on the site. An editor asks for them;
/// the programs that read those files have their own copy.
pub static SCHEMAS: &[(&str, &str)] = &[("libs/azci/src/azci_json.schema.json", "schemas/azci-1.json")];

/// Copies the diagrams of every docs folder to `<site>/docs-flow/<group>/`, and the schemas to their addresses.
pub fn write_assets(project_root: &Path, root_dir: &Path) -> anyhow::Result<()> {
    for (from, to) in SCHEMAS {
        let to = root_dir.join(to);
        if let Some(folder) = to.parent() {
            std::fs::create_dir_all(folder)?;
        }
        std::fs::copy(project_root.join(from), &to).map_err(|e| anyhow::anyhow!("schema {from}: {e}"))?;
    }
    for (dir, group) in DIRS {
        let from = project_root.join("doc").join(dir).join(FLOW_DIR);
        if !from.is_dir() {
            continue;
        }
        let to = root_dir.join(URL_DIR).join(group);
        std::fs::create_dir_all(&to)?;
        for entry in std::fs::read_dir(&from)? {
            let path = entry?.path();
            if path.extension().is_some_and(|e| e == "svg") {
                let name = path.file_name().expect("a file of a folder has a name");
                std::fs::copy(&path, to.join(name))
                    .map_err(|e| anyhow::anyhow!("diagram {}: {e}", path.display()))?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "docs_flow_test.rs"]
mod docs_flow_test;
