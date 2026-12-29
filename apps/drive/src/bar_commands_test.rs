//! The commands of the bar (`bar_commands`) without a window: the table is clean, every command has its action, the names the old
//! `:` and `/` commands had are found, the git shortcuts run git in the shell, a path and a shell line are commands of their own.

use std::collections::BTreeMap;

use azul_appkit::{
    command_bar_rules::{check, filter, Ctx, Registry},
    shortcuts::KIT_SHORTCUTS,
};

use super::*;

/// The names a typed text lists, best first.
fn listed(typed: &str) -> Vec<&'static str> {
    let ctx = Ctx::plain(Registry::new(&COMMANDS, true, 1_000));
    filter(&ctx, typed, &BTreeMap::new(), 200)
        .iter()
        .map(|hit| ctx.registry.get(hit.index).map_or("", |c| c.name))
        .collect()
}

/// What the command called `name` does with `args`.
fn run(name: &str, args: &str) -> Outcome {
    let command = COMMANDS.iter().find(|c| c.name == name).expect("a command of that name");
    outcome(action_of(command.action).expect("every command has an action"), args)
}

#[test]
fn the_table_has_no_empty_twice_used_or_reserved_name() {
    assert!(check(&COMMANDS).is_empty(), "{:?}", check(&COMMANDS));
}

#[test]
fn every_command_runs_the_action_of_its_number() {
    assert_eq!(COMMANDS.len(), ACTIONS.len());
    for (i, command) in COMMANDS.iter().enumerate() {
        assert_eq!(command.action, i, "{} stands at {i}", command.name);
        assert!(action_of(i).is_some());
    }
    assert!(action_of(COMMANDS.len()).is_none());
}

#[test]
fn the_keys_a_command_shows_are_keys_the_app_lists() {
    for command in COMMANDS.iter().filter(|c| !c.keys.is_empty()) {
        let listed = crate::keys::SHORTCUTS.iter().chain(KIT_SHORTCUTS.iter()).any(|s| s.keys == command.keys);
        assert!(listed, "/{} shows {}, which no shortcut table lists", command.name, command.keys);
    }
}

#[test]
fn the_old_colon_commands_are_commands_with_the_same_names() {
    // `:options` `:settings` `:new window` `:new tab` `:about` `:sign in` `:add drive` `:exit` `:quit` `:shortcuts` `:help` `:commands`
    assert_eq!(listed("options")[0], "options");
    assert_eq!(listed("settings")[0], "options", "an alias is a name");
    assert_eq!(listed("new window")[0], "new window");
    assert_eq!(listed("new tab")[0], "new tab");
    assert_eq!(listed("about")[0], "about");
    assert_eq!(listed("sign in")[0], "add drive");
    assert_eq!(listed("add drive")[0], "add drive");
    assert_eq!(listed("exit")[0], "exit");
    assert_eq!(listed("quit")[0], "exit");
    assert_eq!(listed("shortcuts")[0], "shortcuts", "the kit lists the keys page");
    assert_eq!(listed("help")[0], "help", "the kit lists the commands");
    assert_eq!(run("options", ""), Outcome::Do(Action::Options));
    assert_eq!(run("new window", ""), Outcome::Do(Action::NewWindow));
    assert_eq!(run("exit", ""), Outcome::Do(Action::CloseWindow));
    assert_eq!(run("add drive", ""), Outcome::Do(Action::AddDrive));
}

#[test]
fn the_old_slash_actions_are_commands_with_the_same_names() {
    for name in ["status", "log", "git", "switch", "clear", "terminal"] {
        assert_eq!(listed(name)[0], name);
    }
    assert_eq!(listed("st")[0], "status", "a prefix finds it");
    assert_eq!(listed("sw")[0], "switch");
}

#[test]
fn a_path_and_a_shell_line_are_commands_of_their_own() {
    assert_eq!(listed("go ~/Pictures")[0], "go", "the argument stays with the command");
    assert_eq!(listed("cd ..")[0], "go", "cd is go");
    assert_eq!(listed("sh ls -la")[0], "sh");
    assert_eq!(listed("run make")[0], "sh");
    assert_eq!(run("go", "  /usr/share "), Outcome::Go(String::from("/usr/share")));
    assert_eq!(run("sh", "git log -1"), Outcome::Shell(String::from("git log -1")));
}

#[test]
fn a_name_that_looks_like_a_path_is_pointed_to_go_and_sh() {
    for typed in ["usr/bin/env ls", "~/Pictures", "./build.sh", "..", "C:\\Users"] {
        assert!(looks_like_path(typed), "{typed}");
    }
    for typed in ["status", "new folder", "zzz"] {
        assert!(!looks_like_path(typed), "{typed}");
    }
}

#[test]
fn status_starts_no_program_and_the_other_git_commands_run_in_the_shell() {
    assert_eq!(run("status", ""), Outcome::ShowStatus);
    assert_eq!(run("git", ""), Outcome::ShowStatus);
    let Outcome::Run(log) = run("log", "") else { panic!("the log is a line of ours") };
    assert!(log.starts_with("git -c ") && log.ends_with(" log --oneline --graph --decorate -n 30"), "{log}");
    let Outcome::Git(fetch) = run("git", "fetch --all") else { panic!("these words are the person's") };
    assert!(fetch.starts_with("git -c ") && fetch.ends_with(" fetch --all"), "{fetch}");
    assert!(crate::command_line::git_calls(&log).len() == 1 && crate::command_line::git_calls(&fetch).len() == 1);
}

#[test]
fn switch_opens_the_quick_switcher_with_the_name_typed_and_the_rest_act_on_the_bar() {
    assert_eq!(run("switch", "feat"), Outcome::OpenSwitcher(String::from("feat")));
    assert_eq!(run("clear", ""), Outcome::ClearOutput);
    assert_eq!(run("terminal", ""), Outcome::OpenTerminal);
}

#[test]
fn the_search_of_every_drive_takes_its_text_after_the_name() {
    assert_eq!(listed("search all tax")[0], "search all");
    assert_eq!(run("search all", "tax 2025"), Outcome::Do(Action::SearchAllDrives(String::from("tax 2025"))));
}

#[test]
fn the_commands_of_the_palette_are_all_commands() {
    // the nineteen rows of the Cmd+K palette: new folder, new tab, copy, paste, rename, delete, select all, preview pane, navigation
    // pane, properties, copy link, upload, zip, email, add drive, refresh, options, shortcuts, about
    for name in [
        "new folder", "new tab", "copy", "paste", "rename", "delete", "select all", "preview pane", "navigation pane", "properties",
        "share", "upload", "zip", "email", "add drive", "refresh", "options", "shortcuts", "about",
    ] {
        assert_eq!(listed(name)[0], name, "/{name}");
    }
}

#[test]
fn the_last_commands_are_the_ones_of_the_websites_and_deploy_takes_the_proxy_and_the_site() {
    assert_eq!(COMMANDS.len(), 44);
    let last: Vec<_> = COMMANDS[42..].iter().map(|command| (command.name, command.action)).collect();
    assert_eq!(last, [("deploy", 42), ("new website", 43)]);
    assert_eq!(run("new website", ""), Outcome::Do(Action::NewWebsite(crate::new_website::NewIn::OpenFolder)));
    assert_eq!(listed("deploy")[0], "deploy");
    assert_eq!(listed("dep")[0], "deploy", "a prefix finds it");
    assert_eq!(run("deploy", ""), Outcome::Do(Action::Deploy(String::new())));
    assert_eq!(run("deploy", " web pages.example.org "), Outcome::Do(Action::Deploy(String::from("web pages.example.org"))));
}
