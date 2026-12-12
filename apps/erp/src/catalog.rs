//! The catalog: the 30 view files together, the groups and pages of the sidebar, and what each
//! endpoint needs to be seen (design sections 4.3, 5 and 6.7).
//!
//! The files are normalised by `scripts/azerp_views_normalise.py` and packed by `azlin-erp-core`
//! (`data_ui::files()`); this module reads them. Each file has a `menu` block (the pages of the
//! sidebar: key, path, group, view, order); `menu.json` holds the groups in order and the
//! top-level views that are no page, each with its reason; `api_index.json` says which permissions
//! the endpoint of a view needs (`GET /api/sales/companies`) and which registered statement reads it.
//!
//! A page shows only for a role that holds the permissions of its view's endpoint; a group with no
//! visible page is hidden. All of it is plain data: nothing here knows a widget.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;

use crate::views::{View, ViewFile, ViewKind};

/// A group of the sidebar: a section.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Group {
    /// `sales`: the name of the group in the menu entries and in the words (`azerp-group-sales`).
    pub id: String,
    pub key: String,
    /// A Material icon name.
    pub icon: String,
}

/// What an endpoint needs and what reads it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Endpoint {
    /// The permission keys the role must hold, all of them.
    #[serde(default)]
    pub permissions: Vec<String>,
    /// The registered statement of the old query that reads it.
    pub query: Option<String>,
    /// The table the endpoint reads.
    pub table: Option<String>,
    /// The permission was derived by the script (the old API JSON has none for this endpoint).
    #[serde(default)]
    pub derived: bool,
    /// Anyone may call it.
    #[serde(default)]
    pub public: bool,
}

/// A page of the sidebar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    /// The key of the label (`menu.sales_company_list`).
    pub key: String,
    pub path: String,
    /// The index of the group in [`Catalog::groups`].
    pub group: usize,
    /// The view the path shows.
    pub view: Option<String>,
}

/// The shape of `menu.json`.
#[derive(Clone, Debug, Default, Deserialize)]
struct MenuFile {
    #[serde(default)]
    groups: Vec<Group>,
    #[serde(default)]
    excluded: BTreeMap<String, String>,
    #[serde(default)]
    dropped: BTreeMap<String, String>,
}

/// The groups, the pages and the endpoints.
#[derive(Clone, Debug, Default)]
pub struct Catalog {
    pub groups: Vec<Group>,
    /// The pages, by group and then by their order.
    pub pages: Vec<Page>,
    /// The top-level views that are no page, each with its reason.
    pub excluded: BTreeMap<String, String>,
    /// The views the old files had twice, with the view that stays.
    pub dropped: BTreeMap<String, String>,
    api: BTreeMap<String, Endpoint>,
    /// The group of each view's file (the group of the file's first menu entry): where a view that
    /// is no page (a record, a form, a wizard) belongs.
    view_home: BTreeMap<String, usize>,
}

/// The name of a packed file without its folder and its `.json`: `ui/ui.sales.json` -> `sales`.
fn stem(name: &str) -> Option<&str> {
    name.strip_prefix("ui/ui.")?.strip_suffix(".json")
}

impl Catalog {
    /// The catalog and the views of every file in `files` (`(name, text)` as `data_ui::files()`
    /// gives them).
    ///
    /// # Errors
    ///
    /// A file that does not parse, a view id in two files, a menu entry that names a group that
    /// does not exist, or a menu path that shows no view.
    pub fn load(files: &[(&str, &str)]) -> Result<(Catalog, ViewFile), String> {
        let mut catalog = Catalog::default();
        let mut views = ViewFile::default();
        let mut entries: Vec<(String, crate::views::MenuEntry, usize)> = Vec::new();
        for (name, text) in files {
            if *name == "ui/menu.json" {
                let menu: MenuFile = serde_json::from_str(text).map_err(|e| format!("{name}: {e}"))?;
                catalog.groups = menu.groups;
                catalog.excluded = menu.excluded;
                catalog.dropped = menu.dropped;
            } else if *name == "ui/api_index.json" {
                catalog.api = serde_json::from_str(text).map_err(|e| format!("{name}: {e}"))?;
            }
        }
        for (name, text) in files {
            let Some(file_stem) = stem(name) else {
                continue;
            };
            let mut file = ViewFile::parse(text).map_err(|e| format!("{name}: {e}"))?;
            let home = file
                .menu
                .first()
                .map(|e| e.group.clone().unwrap_or_else(|| file_stem.to_string()))
                .or_else(|| catalog.groups.iter().find(|g| g.id == file_stem).map(|g| g.id.clone()))
                .and_then(|id| catalog.groups.iter().position(|g| g.id == id));
            if let Some(home) = home {
                for id in file.views.keys() {
                    catalog.view_home.insert(id.clone(), home);
                }
            }
            for (at, entry) in std::mem::take(&mut file.menu).into_iter().enumerate() {
                entries.push((file_stem.to_string(), entry, at));
            }
            views.merge(file).map_err(|e| format!("{name}: {e}"))?;
        }
        entries.sort_by_key(|(_, entry, at)| (entry.order.unwrap_or(0), *at));
        let mut pages = Vec::with_capacity(entries.len());
        for (file_stem, entry, _) in entries {
            let group_id = entry.group.clone().unwrap_or(file_stem);
            let group = catalog
                .groups
                .iter()
                .position(|g| g.id == group_id)
                .ok_or_else(|| format!("{}: the group {group_id} does not exist", entry.key))?;
            let view = entry
                .view
                .clone()
                .or_else(|| views.route(&entry.path).map(|r| r.view.id.clone()));
            if view.is_none() {
                return Err(format!("{}: the path {} shows no view", entry.key, entry.path));
            }
            pages.push(Page { key: entry.key, path: entry.path, group, view });
        }
        // by group; inside a group the order the entries had (the sort above is stable)
        let mut by_group: Vec<Page> = Vec::with_capacity(pages.len());
        for group in 0..catalog.groups.len() {
            by_group.extend(pages.iter().filter(|p| p.group == group).cloned());
        }
        catalog.pages = by_group;
        Ok((catalog, views))
    }

    /// The catalog and the views of the packed files of `azlin-erp-core`. A file that does not read
    /// is said on stderr and the window shows what it has (nothing).
    #[must_use]
    pub fn embedded() -> (Catalog, ViewFile) {
        Catalog::load(azul_erp_core::data_ui::files()).unwrap_or_else(|why| {
            eprintln!("[AzERP] the view files do not read: {why}");
            (Catalog::default(), ViewFile::default())
        })
    }

    /// The endpoint `method path` (`GET /api/sales/companies`): the path without its query.
    #[must_use]
    pub fn endpoint(&self, method: &str, path: &str) -> Option<&Endpoint> {
        let path = path.split('?').next().unwrap_or(path);
        self.api.get(&format!("{method} {path}"))
    }

    /// Every permission key of the endpoints: what the first administrator holds.
    #[must_use]
    pub fn all_permissions(&self) -> BTreeSet<String> {
        self.api.values().flat_map(|e| e.permissions.iter().cloned()).collect()
    }

    /// How many endpoints the index has.
    #[must_use]
    pub fn endpoints(&self) -> usize {
        self.api.len()
    }

    /// The permissions `view` needs to be seen: those of the endpoint it reads. Empty for a view
    /// that reads none, and for an endpoint the index does not know.
    #[must_use]
    pub fn view_permissions(&self, view: &View) -> Vec<String> {
        view.api_path()
            .and_then(|(method, path)| self.endpoint(method, path))
            .map(|e| e.permissions.clone())
            .unwrap_or_default()
    }

    /// Whether the role with `held` may see `page`.
    #[must_use]
    pub fn page_visible(&self, views: &ViewFile, page: &Page, held: &BTreeSet<String>) -> bool {
        let Some(view) = page.view.as_deref().and_then(|id| views.view(id)) else {
            return true;
        };
        self.view_permissions(view).iter().all(|p| held.contains(p))
    }

    /// The pages `held` may see, in the order of the sidebar.
    #[must_use]
    pub fn visible_pages<'a>(&'a self, views: &ViewFile, held: &BTreeSet<String>) -> Vec<&'a Page> {
        self.pages.iter().filter(|p| self.page_visible(views, p, held)).collect()
    }

    /// The groups `held` may see and the pages of each, in the order of the sidebar: a group with
    /// no visible page is not there. `(index into `groups`, the page's index into `pages`)`.
    #[must_use]
    pub fn visible_groups(&self, views: &ViewFile, held: &BTreeSet<String>) -> Vec<(usize, Vec<usize>)> {
        let mut out: Vec<(usize, Vec<usize>)> = Vec::new();
        for (at, page) in self.pages.iter().enumerate() {
            if !self.page_visible(views, page, held) {
                continue;
            }
            match out.last_mut() {
                Some((group, pages)) if *group == page.group => pages.push(at),
                _ => out.push((page.group, vec![at])),
            }
        }
        out
    }

    /// The page the window is on (an index into [`Catalog::pages`]): the page of the view the path
    /// shows; else the page whose path the window's path is under, the longest one (`/sales/invoices/new`
    /// is under `/sales/invoices`); else the first page of the group the view's file belongs to (the
    /// import and the depreciation run start from the register). `None` for a path no view shows.
    #[must_use]
    pub fn page_of(&self, views: &ViewFile, path: &str) -> Option<usize> {
        let path = path.split('?').next().unwrap_or(path);
        let routed = views.route(path).map(|r| r.view.id.clone());
        if let Some(id) = routed.as_deref() {
            if let Some(at) = self.pages.iter().position(|p| p.view.as_deref() == Some(id)) {
                return Some(at);
            }
        }
        let under = self
            .pages
            .iter()
            .enumerate()
            .filter(|(_, p)| is_under(path, &p.path))
            .max_by_key(|(_, p)| p.path.len())
            .map(|(i, _)| i);
        if under.is_some() {
            return under;
        }
        let home = self.view_home.get(routed.as_deref()?)?;
        self.pages.iter().position(|p| p.group == *home)
    }

    /// The kind of the view a page shows.
    #[must_use]
    pub fn page_kind(&self, views: &ViewFile, page: &Page) -> Option<ViewKind> {
        page.view.as_deref().and_then(|id| views.view(id)).map(|v| v.kind)
    }
}

/// Whether `path` is `base` or a path below it (`/a/b` is under `/a`, `/ab` is not; everything is
/// under `/`, so the root page owns only the root).
fn is_under(path: &str, base: &str) -> bool {
    let base = base.trim_end_matches('/');
    if base.is_empty() {
        return path.trim_end_matches('/').is_empty();
    }
    path == base || path.strip_prefix(base).is_some_and(|rest| rest.starts_with('/'))
}

#[cfg(test)]
#[path = "catalog_test.rs"]
mod catalog_test;
