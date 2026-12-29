use std::{collections::BTreeMap, fs, process::Command};

use super::*;
use crate::git_wire::tests::Bed;

/// A person with a home, and a repository in it.
struct Desk {
    bed: Bed,
    home: PathBuf,
    folder: PathBuf,
    variables: BTreeMap<String, OsString>,
}

impl Desk {
    fn new(name: &str) -> Desk {
        let bed = Bed::new(name);
        let home = fs::canonicalize(bed.folder("home")).unwrap();
        let repository = bed.folder("home/work/shop");
        crate::git_wire::tests::git(&repository, &["init", "-q"], b"");
        let folder = fs::canonicalize(repository.join(".git")).unwrap();
        Desk { bed, home, folder, variables: BTreeMap::new() }
    }

    fn write(&self, name: &str, text: &str) {
        let file = self.home.join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }

    /// What azci reads, as `section.part.name=value`.
    fn ours(&self) -> Result<Vec<String>, Trouble> {
        let variable = |name: &str| self.variables.get(name).cloned();
        let machine = vec![self.bed.0.join("machine.config")];
        let settings = Settings::read(&fs::read_to_string(self.folder.join("config")).unwrap()).unwrap();
        let of = Repository { folder: &self.folder, branch: Some("main"), settings: &settings };
        let found = Person { home: Some(self.home.clone()), variable: &variable, machine }.settings(&of)?;
        Ok(found.0.iter().map(|one| format!("{}.{}{}={}", one.section, one.part.as_ref().map_or(String::new(), |part| format!("{part}.")), one.name, one.value.as_deref().unwrap_or(""))).collect())
    }

    /// What git reads for the same repository, without the settings of the repository itself.
    fn theirs(&self) -> Vec<String> {
        let out = Command::new("git")
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", &self.home)
            .env("GIT_CONFIG_SYSTEM", self.bed.0.join("machine.config"))
            .envs(&self.variables)
            .arg("-C")
            .arg(self.folder.parent().unwrap())
            .args(["config", "--list", "-z", "--show-scope"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let text = String::from_utf8(out.stdout).unwrap();
        let parts: Vec<&str> = text.split('\0').collect();
        parts
            .chunks_exact(2)
            .filter(|two| !["local", "worktree"].contains(&two[0]))
            .map(|two| two[1].split_once('\n').map_or_else(|| format!("{}=", two[1]), |(name, value)| format!("{name}={value}")))
            .collect()
    }
}

#[test]
fn the_files_of_the_person_count_as_git_counts_them() {
    let mut desk = Desk::new("person-files");
    fs::write(desk.bed.0.join("machine.config"), "[core]\n\tautocrlf = input\n[user]\n\tname = machine\n").unwrap();
    desk.write(".config/git/config", "[user]\n\tname = folder\n[include]\n\tpath = more\n");
    desk.write(".config/git/more", "[http]\n\tproxy = http://one\n");
    desk.write(".gitconfig", "[include]\n\tpath = ~/deep/a\n\tpath = none\n[user]\n\tname = home\n[url \"git@github.com:\"]\n\tinsteadOf = gh:\n");
    desk.write("deep/a", "[include]\n\tpath = b\n");
    desk.write("deep/b", "[Core]\n\tbare\n");
    assert_eq!(desk.ours().unwrap(), desk.theirs());
    for (name, value) in [("GIT_CONFIG_COUNT", "2"), ("GIT_CONFIG_KEY_0", "http.https://a.example/.proxy"), ("GIT_CONFIG_VALUE_0", "x"), ("GIT_CONFIG_KEY_1", "user.name"), ("GIT_CONFIG_VALUE_1", "")] {
        desk.variables.insert(name.to_string(), value.into());
    }
    assert_eq!(desk.ours().unwrap(), desk.theirs());
    desk.variables.insert("GIT_CONFIG_GLOBAL".to_string(), desk.home.join("deep/a").into());
    desk.variables.insert("GIT_CONFIG_NOSYSTEM".to_string(), "1".into());
    assert_eq!(desk.ours().unwrap(), desk.theirs());
    desk.variables.insert("XDG_CONFIG_HOME".to_string(), desk.home.join("elsewhere").into());
    desk.variables.remove("GIT_CONFIG_GLOBAL");
    assert_eq!(desk.ours().unwrap(), desk.theirs());
}

#[test]
fn a_file_for_some_repositories_counts_where_git_says() {
    let desk = Desk::new("person-if");
    let folder = desk.folder.display().to_string();
    fs::write(desk.folder.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    let config = fs::read_to_string(desk.folder.join("config")).unwrap() + "[remote \"origin\"]\n\turl = https://github.com/acme/shop\n";
    fs::write(desk.folder.join("config"), config).unwrap();
    let conditions = [
        "gitdir:~/work/", "gitdir:~/WORK/", "gitdir/i:~/WORK/", "gitdir:~/other/", "gitdir:work/", "gitdir:shop/", "gitdir:shop/.git", "gitdir:shop", "gitdir:~/work/*/.git", "gitdir:~/*/.git", "gitdir:~/**/.git", "gitdir:./work/",
        "gitdir:./shop/", "gitdir:~/work/shop/.git", "gitdir:~/work/shop", "gitdir:/", "gitdir:**", "gitdir:*", "gitdir:", "onbranch:main", "onbranch:ma*", "onbranch:main/", "onbranch:other", "onbranch:**",
        "hasconfig:remote.*.url:https://github.com/**", "hasconfig:remote.*.url:https://github.com/*", "hasconfig:remote.*.url:https://github.com/acme/*", "hasconfig:remote.*.url:https://other.example/**", "nothing:x", "gitdirx:/",
    ];
    let whole = [format!("gitdir:{folder}"), format!("gitdir:{}/", desk.home.display()), format!("gitdir:{}", desk.home.display())];
    for condition in conditions.into_iter().map(str::to_string).chain(whole) {
        desk.write(".gitconfig", &format!("[includeIf \"{condition}\"]\n\tpath = more\n"));
        desk.write("more", "[user]\n\tname = more\n");
        assert_eq!(desk.ours().unwrap(), desk.theirs(), "{condition}");
    }
}

#[test]
fn a_file_that_names_itself_comes_to_an_end() {
    let desk = Desk::new("person-circle");
    desk.write(".gitconfig", "[include]\n\tpath = .gitconfig\n");
    assert!(matches!(desk.ours(), Err(Trouble::Broken { .. })));
    // two that name each other twice would be read 2^10 times
    desk.write(".gitconfig", "[include]\n\tpath = more\n\tpath = more\n");
    desk.write("more", "[include]\n\tpath = .gitconfig\n\tpath = .gitconfig\n");
    assert!(matches!(desk.ours(), Err(Trouble::Broken { .. })));
    desk.write(".gitconfig", "[user\n");
    assert!(matches!(desk.ours(), Err(Trouble::Settings { .. })));
}

#[test]
fn a_command_in_the_settings_is_a_text() {
    let desk = Desk::new("person-text");
    let marker = desk.bed.0.join("started");
    desk.write(".gitconfig", &format!("[credential]\n\thelper = \"!touch '{0}'\"\n[core]\n\tfsmonitor = \"touch '{0}'\"\n\tsshCommand = \"touch '{0}'\"\n", marker.display()));
    assert_eq!(desk.ours().unwrap().len(), 3);
    assert!(!marker.exists());
}
