//! A site that is made from nothing: "New site" > WordPress. The person says a title, an address, who the admin is and which database it uses; the
//! program gets the app, puts it on the servers of a network, connects the database and lets the setup run there. No visitor ever meets an installer: the servers keep the
//! site closed until its setup has run.
//!
//! The workspace keeps the name of the admin, never a password. The commands of `azproxy` that do the work are made here, so that the window and a
//! terminal do the same. A password goes to `azproxy` on its standard input and is in no argument and no file.

use serde::{Deserialize, Serialize};

use crate::{
    admin_model::{Id, Workspace},
    databases::{read_address, Database, DbAccess, PASSWORD_NAME},
    databases_backend::{BindPlan, SiteKinds},
    page_file::PageFile,
    pages::PagesCtx,
    pages_backend::Delivery,
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

/// The longest title of a site, the longest name of an admin and the longest e-mail address, in characters.
pub const TITLE_MAX: usize = 200;
pub const ADMIN_MAX: usize = 60;
pub const EMAIL_MAX: usize = 100;
/// The name of the database on the servers.
const DATABASE_ALIAS: &str = "main";

/// The app that a site was made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AppKind {
    WordPress,
}

impl AppKind {
    /// The name of its template (`azproxy template init`).
    #[must_use]
    pub const fn template(self) -> &'static str {
        match self {
            AppKind::WordPress => "wordpress",
        }
    }

    /// Its name as its makers write it.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            AppKind::WordPress => "WordPress",
        }
    }

    /// The kinds of database that it can use: its template says it.
    #[must_use]
    pub fn databases(self) -> SiteKinds {
        SiteKinds::of_template(self.template())
    }

    /// The path of the page where its admin signs in.
    #[must_use]
    pub const fn admin_path(self) -> &'static str {
        match self {
            AppKind::WordPress => "/wp-admin/",
        }
    }
}

/// What the workspace knows of the app of a page.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageApp {
    pub kind: AppKind,
    /// The name the admin signs in with.
    pub admin: String,
}

/// The languages that are offered for a new site: the word of WordPress, and the name of the language in itself.
pub static LANGUAGES: [(&str, &str); 2] = [("de_DE_formal", "Deutsch (Sie)"), ("en_US", "English")];

/// The database of a new site. A database in a file on one server is for trying out, and no site goes live on it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SiteData {
    /// One of the list.
    Known(Id),
    /// Another one, at this address.
    New(String),
}

/// Where the files of a new site come from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SiteFiles {
    /// From the makers of the app, compared with their checksums.
    Fetched,
    /// They lie in this folder: AzDrive made it, and the person has put a theme or plugins into it.
    Folder(String),
}

/// What the form says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewSite {
    pub files: SiteFiles,
    pub title: String,
    pub address: String,
    pub admin: String,
    pub email: String,
    pub language: String,
    pub network: Id,
    pub data: SiteData,
}

/// What is made, checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MakePlan {
    pub kind: AppKind,
    pub files: SiteFiles,
    pub host: String,
    /// The name of the network, and its proxies.
    pub network: String,
    pub proxies: Vec<String>,
    pub title: String,
    pub admin: String,
    pub email: String,
    pub language: String,
    pub database: BindPlan,
}

/// The passwords that go with a plan.
#[derive(Clone, Debug)]
pub struct MakeSecrets {
    /// The one of the database.
    pub database: Secret,
}

/// Where the work is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum MakeStep {
    /// The app is fetched and packed.
    Files,
    /// The file goes to the servers.
    Servers,
    /// The servers connect to the database.
    Database,
    /// The setup runs on a server.
    Setup,
}

impl MakeStep {
    /// The steps, in order.
    pub const ALL: [MakeStep; 4] = [MakeStep::Files, MakeStep::Servers, MakeStep::Database, MakeStep::Setup];

    /// What the step does, for a site made of `files`.
    #[must_use]
    pub fn words(self, files: &SiteFiles) -> Words {
        Words::new(match (self, files) {
            (MakeStep::Files, SiteFiles::Fetched) => "azworkspace-newsite-step-files",
            (MakeStep::Files, SiteFiles::Folder(_)) => "azworkspace-newsite-step-folder",
            (MakeStep::Servers, _) => "azworkspace-newsite-step-servers",
            (MakeStep::Database, _) => "azworkspace-newsite-step-database",
            (MakeStep::Setup, _) => "azworkspace-newsite-step-setup",
        })
    }
}

/// How an order for the app of a site ended: its setup, or a new password. One that was refused is a [`crate::pages_backend::PagesError`].
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrderEnd {
    Done,
    /// The site was there before: nothing was changed, and the password of the order is none.
    WasThere,
    Runs,
    Waits(OrderWait),
    /// It was under way, and nobody can say whether it happened.
    NoAnswer,
    /// A server gave an answer that this program does not know.
    NotKnown,
}

/// What an order waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrderWait {
    /// The database of the site.
    Database,
    /// A server: the version is not there yet, its app runner does not answer, or another one is at it.
    Server,
    /// An answer of the database, which does not say now how the site stands.
    Answer,
}

impl OrderEnd {
    /// Whether the password of the order is, or can still become, the one of the admin.
    #[must_use]
    pub fn password_holds(self) -> bool {
        match self {
            OrderEnd::Done | OrderEnd::Runs | OrderEnd::Waits(_) | OrderEnd::NoAnswer | OrderEnd::NotKnown => true,
            OrderEnd::WasThere => false,
        }
    }

    /// Whether visitors reach the site: it is closed until its setup is over.
    #[must_use]
    pub fn is_open(self) -> bool {
        match self {
            OrderEnd::Done | OrderEnd::WasThere => true,
            OrderEnd::Runs | OrderEnd::Waits(_) | OrderEnd::NoAnswer | OrderEnd::NotKnown => false,
        }
    }

    /// The words for a setup.
    #[must_use]
    pub fn setup_words(self) -> &'static str {
        match self {
            OrderEnd::Done => "azworkspace-newsite-done",
            OrderEnd::WasThere => "azworkspace-newsite-was-there",
            OrderEnd::Runs => "azworkspace-newsite-later",
            OrderEnd::Waits(OrderWait::Database) => "azworkspace-newsite-waits-database",
            OrderEnd::Waits(OrderWait::Server) => "azworkspace-newsite-waits-server",
            OrderEnd::Waits(OrderWait::Answer) => "azworkspace-newsite-waits-answer",
            OrderEnd::NoAnswer => "azworkspace-newsite-no-answer",
            OrderEnd::NotKnown => "azworkspace-newsite-not-known",
        }
    }

    /// The line of the activity list for a setup.
    #[must_use]
    pub fn setup_log(self) -> &'static str {
        match self {
            OrderEnd::Done => "azworkspace-newsite-log-done",
            OrderEnd::WasThere => "azworkspace-newsite-log-was-there",
            OrderEnd::Runs | OrderEnd::Waits(_) | OrderEnd::NoAnswer | OrderEnd::NotKnown => "azworkspace-newsite-log-open",
        }
    }

    /// The line of the activity list for a new password.
    #[must_use]
    pub fn password_log(self) -> &'static str {
        match self {
            OrderEnd::Done => "azworkspace-newsite-log-password-done",
            OrderEnd::WasThere => "azworkspace-newsite-log-password-unchanged",
            OrderEnd::Runs | OrderEnd::Waits(_) | OrderEnd::NoAnswer | OrderEnd::NotKnown => "azworkspace-newsite-log-password-open",
        }
    }

    /// The words for a new password.
    #[must_use]
    pub fn password_words(self) -> &'static str {
        match self {
            OrderEnd::Done => "azworkspace-newsite-password-done",
            OrderEnd::WasThere => "azworkspace-newsite-password-unchanged",
            OrderEnd::Runs | OrderEnd::Waits(_) => "azworkspace-newsite-password-later",
            OrderEnd::NoAnswer => "azworkspace-newsite-password-no-answer",
            OrderEnd::NotKnown => "azworkspace-newsite-not-known",
        }
    }
}

/// Where the address of a new site leads, by the DNS of this computer.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DomainLook {
    /// To a server of the site.
    Here,
    /// To a server of the site, and none of them has a certificate for it: browsers refuse the site until it is connected.
    NoCertificate,
    /// To these addresses, which are none of its servers: another server, or a service in front of them.
    Elsewhere(Vec<String>),
    /// This computer does not find it: the site waits for its domain.
    NotFound,
    /// Nobody looked.
    NotLooked,
}

/// A site that was made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MadeSite {
    pub file: PageFile,
    pub delivery: Delivery,
    pub end: OrderEnd,
    /// The password of the order; it is the one of the admin when [`OrderEnd::password_holds`].
    pub password: Secret,
    pub domain: DomainLook,
    pub binding: SiteBinding,
}

/// Which database a site that was made has.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SiteBinding {
    /// The one of the form.
    OfTheForm,
    /// The one it had: the site was on the servers already, and nothing of it was changed.
    ItsOwn,
}

/// The page of a site that was made, and what became of its database in the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotedSite {
    pub id: Id,
    pub database: DatabaseNote,
}

/// What the list of the databases has of the one of a new site.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DatabaseNote {
    Noted,
    /// The site has it, and the list does not: why.
    LeftOut(Words),
    /// Nobody asked the servers which one the site has.
    NotKnown,
}

/// The order for a new password, and the password.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MadePassword {
    pub end: OrderEnd,
    pub password: Secret,
}

/// A new password for the admin of a site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PasswordPlan {
    pub host: String,
    pub network: String,
    pub admin: String,
}

impl PasswordPlan {
    /// The arguments of `azproxy`; the password goes to the standard input.
    #[must_use]
    pub fn args(&self) -> Vec<String> {
        ["site", "password", &self.host, &self.admin, "--network", &self.network, "--json"].map(str::to_string).to_vec()
    }
}

impl MakePlan {
    /// `azproxy template init` for the folder `dir`.
    #[must_use]
    pub fn init_args(&self, dir: &str) -> Vec<String> {
        ["template", "init", self.kind.template(), dir, "--site", &self.host, "--language", &self.language, "--database", "outside", "--download"].map(str::to_string).to_vec()
    }

    /// `azproxy package` of the folder into `file`.
    #[must_use]
    pub fn package_args(&self, dir: &str, file: &str) -> Vec<String> {
        ["package", dir, file].map(str::to_string).to_vec()
    }

    /// `azproxy deploy` of the file: the servers have it, and nobody sees it before the site has its database.
    #[must_use]
    pub fn deploy_args(&self, file: &str) -> Vec<String> {
        self.on_network(["deploy", file, "--site", &self.host, "--setup-later"].map(str::to_string).to_vec())
    }

    /// `azproxy deploy --percent 100` of `version`, which is on the servers. The site stays closed until its setup has run.
    #[must_use]
    pub fn live_args(&self, version: u64) -> Vec<String> {
        self.on_network(["deploy", "--percent", "100", "--site", &self.host, "--version", &version.to_string(), "--setup-later"].map(str::to_string).to_vec())
    }

    /// The commands that connect the database: its password (from the standard input), its address, and a look whether it answers.
    #[must_use]
    pub fn database_args(&self) -> [Vec<String>; 3] {
        let bind = &self.database;
        [BindPlan::set_secret_args(&self.host, PASSWORD_NAME), bind.args(), BindPlan::check_args(&self.host, &bind.alias)].map(|args| self.on_network(args))
    }

    /// `azproxy site setup` with the values in `file`; the password of the admin goes to the standard input.
    #[must_use]
    pub fn setup_args(&self, file: &str) -> Vec<String> {
        self.on_network(["site", "setup", &self.host, file, "--json"].map(str::to_string).to_vec())
    }

    /// The values of the setup (`setup.json`). No password is in them.
    #[must_use]
    pub fn setup_json(&self) -> String {
        self.setup_over(serde_json::Map::new())
    }

    /// The same for a folder that has values of its own already (`own`): what the form does not ask for stays, as whether search engines may list
    /// the site, its theme and its plugins. `None`: `own` is no list of values.
    #[must_use]
    pub fn setup_json_over(&self, own: &[u8]) -> Option<String> {
        serde_json::from_slice(own).ok().map(|own| self.setup_over(own))
    }

    fn setup_over(&self, mut values: serde_json::Map<String, serde_json::Value>) -> String {
        for (name, value) in [("title", self.title.as_str()), ("admin", &self.admin), ("email", &self.email), ("language", &self.language), ("database", "outside")] {
            values.insert(name.to_string(), value.into());
        }
        serde_json::to_string_pretty(&values).unwrap_or_default() + "\n"
    }

    fn on_network(&self, mut args: Vec<String>) -> Vec<String> {
        args.extend(["--network".to_string(), self.network.clone()]);
        args
    }
}

/// The name of an admin that `text` gives, or what is wrong with it.
///
/// # Errors
///
/// It is empty, too long, or holds a letter that WordPress takes out of a name (`-admin`).
pub fn read_admin(text: &str) -> Outcome<String> {
    let text = text.trim();
    let good = !text.is_empty() && text.len() <= ADMIN_MAX && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-@".contains(&b));
    if good { Ok(text.to_string()) } else { Err(Words::new("azworkspace-newsite-admin-invalid").arg("max", ADMIN_MAX)) }
}

/// The name an admin gets when nobody types one: the part of the e-mail address before the `@`.
#[must_use]
pub fn admin_of(email: &str) -> String {
    let name: String = email.split('@').next().unwrap_or("").chars().filter(|c| c.is_ascii_alphanumeric() || "._-".contains(*c)).take(ADMIN_MAX).collect();
    if name.is_empty() { "admin".to_string() } else { name.to_ascii_lowercase() }
}

fn read_email(text: &str) -> Outcome<String> {
    let text = text.trim();
    let good = text.len() <= EMAIL_MAX && text.bytes().all(|b| b.is_ascii_graphic()) && text.split_once('@').is_some_and(|(name, host)| !name.is_empty() && !host.contains('@') && host.contains('.') && !host.starts_with('.') && !host.ends_with('.'));
    if good { Ok(text.to_string()) } else { Err(Words::new("azworkspace-newsite-email-invalid")) }
}

fn file_of(host: &str) -> PageFile {
    PageFile { path: format!("{host}.sdt"), name: host.to_string(), ..PageFile::default() }
}

impl Workspace {
    /// The address that the form begins with: `www` at the first domain, when no page has it.
    #[must_use]
    pub fn free_address(&self) -> Option<String> {
        self.domains.iter().map(|domain| format!("www.{}", domain.name)).find(|host| !self.pages.list.iter().any(|page| page.address == *host))
    }

    /// The databases of the list that a new site of the app `kind` at `host` can have: of a kind that the app can use, and those that no other
    /// site uses.
    pub fn free_databases<'a>(&'a self, kind: AppKind, host: &'a str) -> impl Iterator<Item = &'a Database> {
        let (host, kinds) = (host.trim(), kind.databases());
        self.databases.list.iter().filter(move |database| kinds.fits(database.engine) && database.bindings.iter().all(|binding| binding.host.eq_ignore_ascii_case(host)))
    }

    /// Checks the form.
    ///
    /// # Errors
    ///
    /// The person may not; a field is wrong; another page has the address; the network has no server; the database belongs to another site.
    pub fn plan_new_site(&self, c: &PagesCtx<'_>, form: &NewSite) -> Outcome<MakePlan> {
        self.may_change_pages(c)?;
        let host = crate::page_link::public_name(&form.address, c.limits).ok_or_else(|| Words::new("azworkspace-pages-address-invalid").arg("name", form.address.trim()))?;
        if self.pages.list.iter().any(|page| page.address == host) {
            return Err(Words::new("azworkspace-pages-address-exists").arg("name", &host));
        }
        // The name of the site goes into the page of the workspace too: the same checks as the page that is made in the end, on a copy.
        self.clone().note_pushed(c, &file_of(&host), &host, &form.network)?;
        let proxies = self.network_proxies(&form.network);
        let network = self.network(&form.network).map(|n| n.name.clone()).filter(|_| !proxies.is_empty()).ok_or_else(|| Words::new("azworkspace-file-no-servers"))?;
        let title = form.title.trim();
        let title = if title.is_empty() { host.clone() } else { title.chars().filter(|c| !c.is_control()).take(TITLE_MAX).collect() };
        let address = match &form.data {
            SiteData::New(address) => address.clone(),
            SiteData::Known(id) => {
                let known = self.database(id).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", id))?;
                if let Some(other) = known.bindings.iter().find(|binding| !binding.host.eq_ignore_ascii_case(&host)) {
                    return Err(Words::new("azworkspace-newsite-database-used").arg("name", &known.name).arg("host", &other.host));
                }
                known.address.clone()
            }
        };
        let language = LANGUAGES.iter().map(|(word, _)| *word).find(|word| *word == form.language).unwrap_or(LANGUAGES[1].0).to_string();
        let (admin, email) = (read_admin(&form.admin)?, read_email(&form.email)?);
        let (engine, url) = read_address(&address, c.limits.database_address_chars)?;
        let kind = AppKind::WordPress;
        if let Some(why) = kind.databases().why_not(engine, kind.label()) {
            return Err(why);
        }
        let database = BindPlan { host: host.clone(), alias: DATABASE_ALIAS.to_string(), engine, url, access: DbAccess::ReadWrite, secret_name: Some(PASSWORD_NAME.to_string()) };
        Ok(MakePlan { kind, files: form.files.clone(), network, proxies, title, admin, email, language, database, host })
    }

    /// The site is made: its page, the name of its admin and its database are kept.
    ///
    /// # Errors
    ///
    /// As [`Workspace::note_pushed`].
    pub fn note_new_site(&mut self, c: &PagesCtx<'_>, plan: &MakePlan, form: &NewSite, file: &PageFile, binding: SiteBinding) -> Outcome<NotedSite> {
        let id = self.note_pushed(c, file, &plan.host, &form.network)?;
        let taken = self.pages.list.iter().any(|page| page.id != id && page.name.eq_ignore_ascii_case(&plan.title));
        if let Some(page) = self.pages.list.iter_mut().find(|page| page.id == id) {
            if !taken {
                page.name = plan.title.chars().take(c.limits.name_chars).collect();
            }
            page.app = Some(PageApp { kind: plan.kind, admin: plan.admin.clone() });
        }
        let database = match binding {
            SiteBinding::OfTheForm => self.note_database(c, plan, form).map_or_else(DatabaseNote::LeftOut, |()| DatabaseNote::Noted),
            SiteBinding::ItsOwn => DatabaseNote::NotKnown,
        };
        Ok(NotedSite { id, database })
    }

    fn note_database(&mut self, c: &PagesCtx<'_>, plan: &MakePlan, form: &NewSite) -> Outcome<()> {
        let bind = &plan.database;
        let database = match &form.data {
            SiteData::Known(id) => id.clone(),
            SiteData::New(_) => self.add_database_with_secret(c, &plan.host.chars().take(crate::databases::DATABASE_NAME_MAX).collect::<String>(), &bind.url, bind.secret_name.as_deref())?.id,
        };
        self.set_database_secret_name(c, &database, bind.secret_name.as_deref())?;
        self.bind_site(c, &database, &plan.host, &bind.alias, bind.access)?;
        Ok(())
    }

    /// The plan of a new password for the admin of a page.
    ///
    /// # Errors
    ///
    /// The person may not; the page has no app that this program made, no address or no network; the name is none.
    pub fn plan_password(&self, c: &PagesCtx<'_>, page: &str, admin: &str) -> Outcome<PasswordPlan> {
        self.may_change_pages(c)?;
        let page = self.page(page).filter(|page| page.app.is_some()).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", page))?;
        let network = page.networks.iter().find_map(|id| self.network(id)).map(|network| network.name.clone()).ok_or_else(|| Words::new("azworkspace-file-no-servers"))?;
        Ok(PasswordPlan { host: page.address.clone(), network, admin: read_admin(admin)? })
    }
}

#[cfg(test)]
#[path = "new_site_test.rs"]
mod new_site_test;
