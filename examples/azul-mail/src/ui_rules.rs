//! File > Info > Rules (beta): the rules of an account, `rules.json` ([`crate::rules`]).
//!
//! A rule says "when a message is from this address, or has this word in its subject, then file it in a folder, mark it
//! read, star it or delete it". The page lists the rules of the account (each can be switched off or deleted) and makes
//! a new one from a short form. A rule is for the mail that arrives from now on ([`crate::rules_run`]): after each
//! Send / Receive the new mail of the Inbox is looked at and the actions are carried out. Every change is written at
//! once, one write of an account at a time ([`Writes`]).
//!
//! A file that cannot be read is left as it is: the page says why and writes nothing until the file is mended.

use std::collections::{BTreeMap, BTreeSet};

use azul::{
    callbacks::{
        ButtonOnClickCallbackType, CheckBoxOnToggleCallbackType, DropDownOnChoiceChangeCallbackType,
        TextInputOnTextInputCallbackType,
    },
    prelude::*,
    str::String as AzString,
    vec::StringVec,
    widgets::{CheckBoxState, DropDown, OnTextInputReturn, TextInputState, TextInputValid},
};
use azul_appkit::{
    backstage::{command_button, note, page as backstage_page, section},
    l10n::{self, t, t_args, Arg},
};

use crate::{
    account::Account,
    ids,
    listing::OUTBOX_KEY,
    rules::{Action, Condition, Match, Rule, RuleSet},
    rules_run, spawn_io, ui_backstage, with_app, IoJob, MailApp,
};

/// What the new rule does, in the order the page offers it.
pub(crate) const ACTIONS: [&str; 4] = [
    "azmail-rules-act-move",
    "azmail-rules-act-read",
    "azmail-rules-act-star",
    "azmail-rules-act-delete",
];

/// The form of a new rule.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Draft {
    /// The address (or a part of it) the message is from.
    pub(crate) from: String,
    /// The word the subject has.
    pub(crate) subject: String,
    /// An index into [`ACTIONS`].
    pub(crate) action: usize,
    /// An index into the folders the rule can file in, for "move to a folder".
    pub(crate) folder: usize,
}

/// The page's state.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Page {
    /// The id of the account the rules are of.
    pub(crate) account: String,
    pub(crate) rules: RuleSet,
    /// Why the file cannot be used: nothing is written then.
    pub(crate) unreadable: Option<String>,
    pub(crate) draft: Draft,
    /// What is wrong with the form.
    pub(crate) notice: String,
}

/// The writes of the rules files: an account's file is written by one Thread at a time, so that an older change never
/// lands after a newer one. A change that comes while a write runs waits and replaces what waited before it.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Writes {
    busy: BTreeSet<String>,
    queued: BTreeMap<String, String>,
}

impl Writes {
    /// `json` is to be the file of `account`: it comes back when it can be written now (and the account is busy
    /// then), `None` when a write is running and this waits for it.
    pub(crate) fn offer(&mut self, account: &str, json: String) -> Option<String> {
        if self.busy.contains(account) {
            self.queued.insert(account.to_string(), json);
            None
        } else {
            self.busy.insert(account.to_string());
            Some(json)
        }
    }

    /// The write of `account` is over: what waited for it, to be written now (the account stays busy), or `None`
    /// (and the account is free).
    pub(crate) fn done(&mut self, account: &str) -> Option<String> {
        let next = self.queued.remove(account);
        if next.is_none() {
            self.busy.remove(account);
        }
        next
    }
}

/// Whether the rules run for this account: its mail is on a server (IMAP, JMAP) that has folders to file in.
pub(crate) fn applies_to(account: &Account) -> bool {
    !account.is_azlin() && crate::sources::has_server_folders(account)
}

/// The page of `account_id`, read from its file.
fn read_page(s: &MailApp, account_id: &str) -> Page {
    let (rules, unreadable) = match rules_run::read_rules(&s.root, account_id) {
        Ok(rules) => (rules, None),
        Err(why) => (RuleSet::default(), Some(why)),
    };
    Page {
        account: account_id.to_string(),
        rules,
        unreadable,
        draft: Draft::default(),
        notice: String::new(),
    }
}

/// Opens the page for the account shown, or for the first account that has rules to run.
pub(crate) fn open(s: &mut MailApp) {
    let chosen = s
        .current_account()
        .filter(|a| applies_to(a))
        .or_else(|| s.accounts.iter().find(|a| applies_to(a)))
        .map(|a| a.id.clone());
    s.rules_page = chosen.map(|id| read_page(s, &id));
    s.editor = None;
    s.backstage = Some(ui_backstage::PAGE_RULES);
}

/// The next free id of a rule (`r1`, `r2`, ...).
pub(crate) fn next_id(set: &RuleSet) -> String {
    (1_u64..)
        .map(|n| format!("r{n}"))
        .find(|id| set.rules.iter().all(|r| r.id != *id))
        .unwrap_or_else(|| String::from("r1"))
}

/// The rule the form describes.
///
/// # Errors
///
/// The key of the sentence that says what is missing: no address and no word, or no folder to file in.
pub(crate) fn build_rule(draft: &Draft, folders: &[String], set: &RuleSet) -> Result<Rule, &'static str> {
    let mut conditions = Vec::new();
    let from = draft.from.trim();
    if !from.is_empty() {
        conditions.push(Condition::From {
            how: Match::Contains,
            value: from.to_string(),
        });
    }
    let subject = draft.subject.trim();
    if !subject.is_empty() {
        conditions.push(Condition::Subject {
            how: Match::Contains,
            value: subject.to_string(),
        });
    }
    if conditions.is_empty() {
        return Err("azmail-rules-need-condition");
    }
    let action = match draft.action {
        0 => Action::MoveTo {
            folder: folders.get(draft.folder).cloned().ok_or("azmail-rules-need-folder")?,
        },
        1 => Action::MarkRead,
        2 => Action::Flag,
        _ => Action::Delete,
    };
    let mut rule = Rule {
        id: next_id(set),
        name: String::new(),
        enabled: true,
        all: true,
        conditions,
        actions: vec![action],
        stop: false,
    };
    rule.name = describe(&rule);
    Ok(rule)
}

/// What a rule says, in a line: "If the message is from billing@shop.example, file it in Receipts."
pub(crate) fn describe(rule: &Rule) -> String {
    let said = |c: &Condition| match c {
        Condition::From { value, .. } => Some(t_args("azmail-rules-if-from", &[("value", Arg::from(value.as_str()))])),
        Condition::To { value, .. } => Some(t_args("azmail-rules-if-to", &[("value", Arg::from(value.as_str()))])),
        Condition::Subject { value, .. } => {
            Some(t_args("azmail-rules-if-subject", &[("value", Arg::from(value.as_str()))]))
        }
        _ => None,
    };
    let when: Vec<String> = rule.conditions.iter().filter_map(said).collect();
    // A rule with a condition this page has no sentence for (a header, a size) is shown by its name.
    if when.len() != rule.conditions.len() && !rule.name.is_empty() {
        return rule.name.clone();
    }
    let then: Vec<String> = rule
        .actions
        .iter()
        .map(|a| match a {
            Action::MoveTo { folder } => t_args("azmail-rules-then-move", &[("folder", Arg::from(folder.as_str()))]),
            Action::MarkRead => t("azmail-rules-then-read"),
            Action::Flag => t("azmail-rules-then-star"),
            Action::Tag { tag } => t_args("azmail-rules-then-tag", &[("tag", Arg::from(tag.as_str()))]),
            Action::Delete => t("azmail-rules-then-delete"),
            Action::Forward { address } => {
                t_args("azmail-rules-then-forward", &[("address", Arg::from(address.as_str()))])
            }
        })
        .collect();
    let word = t(if rule.all { "azmail-rules-and" } else { "azmail-rules-or" });
    t_args(
        "azmail-rules-summary",
        &[
            ("when", Arg::from(when.join(&format!(" {word} ")))),
            ("then", Arg::from(then.join(", "))),
        ],
    )
}

/// The names of the folders of `account_id` a rule can file in: the folders the server has, but the Inbox.
pub(crate) fn folder_names(s: &MailApp, account_id: &str) -> Vec<String> {
    let Some(at) = s.accounts.iter().position(|a| a.id == account_id) else {
        return Vec::new();
    };
    s.folders.get(at).map_or_else(Vec::new, |list| {
        list.iter()
            .filter(|f| f.key != OUTBOX_KEY && f.key != rules_run::FOLDER)
            .map(|f| f.display.clone())
            .collect()
    })
}

// ==== The page ====

/// The page's content.
pub(crate) fn page(s: &MailApp, app: &RefAny) -> Dom {
    let mut children = vec![note("azmail-rules-intro")];
    let Some(state) = s.rules_page.as_ref() else {
        children.push(note("azmail-rules-no-server"));
        return backstage_page("azmail-rules-title", children);
    };
    let Some(account) = s.accounts.iter().find(|a| a.id == state.account) else {
        children.push(note("azmail-rules-no-server"));
        return backstage_page("azmail-rules-title", children);
    };
    children.push(note(&t_args("azmail-rules-of", &[("account", Arg::from(account.sender()))])));
    if let Some(why) = &state.unreadable {
        children.push(note(&t_args("azmail-rules-unreadable", &[("why", Arg::from(why.as_str()))])));
        return backstage_page("azmail-rules-title", children);
    }
    if state.rules.rules.is_empty() {
        children.push(note("azmail-rules-none"));
    }
    for rule in &state.rules.rules {
        children.push(rule_row(rule, app));
    }
    children.push(section("azmail-rules-new"));
    if !state.notice.is_empty() {
        children.push(note(&state.notice));
    }
    children.push(form(state, &folder_names(s, &state.account), app));
    backstage_page("azmail-rules-title", children)
}

/// What a row's controls need to find their rule.
struct RuleRef {
    app: RefAny,
    id: String,
}

/// A rule: its check box (on or off) with what it says, and a button that deletes it.
fn rule_row(rule: &Rule, app: &RefAny) -> Dom {
    let said = describe(rule);
    let data = || {
        RefAny::new(RuleRef {
            app: app.clone(),
            id: rule.id.clone(),
        })
    };
    let toggle = CheckBox::create(rule.enabled)
        .with_accessibility_name(l10n::label(&said))
        .with_on_toggle(data(), on_toggle as CheckBoxOnToggleCallbackType)
        .dom();
    let delete = Button::create(l10n::label("azmail-rules-delete"))
        .with_icon("delete")
        .with_on_click(data(), on_delete as ButtonOnClickCallbackType)
        .dom();
    Dom::create_div()
        .with_css(
            "display: flex; flex-direction: row; align-items: center; padding: 6px 0px; max-width: 720px; \
             border-bottom: 1px solid system:separator;",
        )
        .with_child(toggle)
        .with_child(
            Dom::create_span_with_text(AzString::from(said))
                .with_css("flex-grow: 1; margin-left: 8px; min-width: 0px; overflow-wrap: anywhere;"),
        )
        .with_child(delete)
}

/// Which field of the form a text input is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    From,
    Subject,
}

struct FieldRef {
    app: RefAny,
    field: Field,
}

fn text(app: &RefAny, field: Field, value: &str, id: AzString) -> Dom {
    TextInput::create()
        .with_text(value)
        .with_on_text_input(
            RefAny::new(FieldRef {
                app: app.clone(),
                field,
            }),
            on_field as TextInputOnTextInputCallbackType,
        )
        .dom()
        .with_id(id)
}

/// A line of text over a control.
fn labelled(key: &str, control: Dom) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: column; margin-bottom: 8px; max-width: 420px;")
        .with_child(note(key))
        .with_child(control)
}

/// The form of a new rule.
fn form(state: &Page, folders: &[String], app: &RefAny) -> Dom {
    let actions: Vec<AzString> = ACTIONS.iter().map(|k| l10n::label(k)).collect();
    let mut form = Dom::create_div()
        .with_css("display: flex; flex-direction: column;")
        .with_child(labelled("azmail-rules-from", text(app, Field::From, &state.draft.from, ids::RULES_FROM)))
        .with_child(labelled(
            "azmail-rules-subject",
            text(app, Field::Subject, &state.draft.subject, ids::RULES_SUBJECT),
        ))
        .with_child(labelled(
            "azmail-rules-do",
            DropDown::create(StringVec::from_vec(actions))
                .with_selected(state.draft.action.min(ACTIONS.len() - 1))
                .with_accessibility_name(l10n::label("azmail-rules-do"))
                .with_on_choice_change(app.clone(), on_action as DropDownOnChoiceChangeCallbackType)
                .dom()
                .with_id(ids::RULES_ACTION),
        ));
    if state.draft.action == 0 {
        let names: Vec<AzString> = folders.iter().map(|f| AzString::from(f.as_str())).collect();
        form = form.with_child(labelled(
            "azmail-rules-folder",
            DropDown::create(StringVec::from_vec(names))
                .with_selected(state.draft.folder.min(folders.len().saturating_sub(1)))
                .with_accessibility_name(l10n::label("azmail-rules-folder"))
                .with_on_choice_change(app.clone(), on_folder as DropDownOnChoiceChangeCallbackType)
                .dom()
                .with_id(ids::RULES_FOLDER),
        ));
    }
    form.with_child(
        Dom::create_div()
            .with_css("display: flex; flex-direction: row; margin-top: 4px;")
            .with_child(command_button(
                "azmail-rules-add",
                "add",
                ids::RULES_ADD,
                app.clone(),
                on_add as ButtonOnClickCallbackType,
            )),
    )
}

extern "C" fn on_field(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let target = data.downcast_ref::<FieldRef>().map(|r| (r.app.clone(), r.field));
    if let Some((mut app, field)) = target {
        let text = state.get_text().as_str().to_string();
        if let Some(mut s) = app.downcast_mut::<MailApp>() {
            if let Some(page) = s.rules_page.as_mut() {
                match field {
                    Field::From => page.draft.from = text,
                    Field::Subject => page.draft.subject = text,
                }
            }
        }
    }
    OnTextInputReturn {
        update: Update::DoNothing,
        valid: TextInputValid::Yes,
    }
}

extern "C" fn on_action(mut data: RefAny, _info: CallbackInfo, index: usize) -> Update {
    with_app(&mut data, |s, _| {
        if let Some(page) = s.rules_page.as_mut() {
            page.draft.action = index.min(ACTIONS.len() - 1);
            page.notice.clear();
        }
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

extern "C" fn on_folder(mut data: RefAny, _info: CallbackInfo, index: usize) -> Update {
    with_app(&mut data, |s, _| {
        if let Some(page) = s.rules_page.as_mut() {
            page.draft.folder = index;
        }
        Update::DoNothing
    })
    .unwrap_or(Update::DoNothing)
}

extern "C" fn on_add(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, |s, app| {
        add(s, &mut info, app);
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

extern "C" fn on_toggle(mut data: RefAny, mut info: CallbackInfo, state: CheckBoxState) -> Update {
    let Some((mut app, id)) = data.downcast_ref::<RuleRef>().map(|r| (r.app.clone(), r.id.clone())) else {
        return Update::DoNothing;
    };
    with_app(&mut app, |s, app| {
        change(s, &mut info, app, |set| {
            if let Some(rule) = set.rules.iter_mut().find(|r| r.id == id) {
                rule.enabled = state.checked;
            }
        });
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

extern "C" fn on_delete(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, id)) = data.downcast_ref::<RuleRef>().map(|r| (r.app.clone(), r.id.clone())) else {
        return Update::DoNothing;
    };
    with_app(&mut app, |s, app| {
        change(s, &mut info, app, |set| set.rules.retain(|r| r.id != id));
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

/// "Add rule": the form's rule joins the list and is written.
fn add(s: &mut MailApp, info: &mut CallbackInfo, app: RefAny) {
    let Some(page) = s.rules_page.as_ref() else {
        return;
    };
    let folders = folder_names(s, &page.account);
    let built = build_rule(&page.draft, &folders, &page.rules).and_then(|rule| {
        let mut proposed = page.rules.clone();
        proposed.rules.push(rule);
        match proposed.check() {
            Ok(()) => Ok(proposed),
            Err(_) => Err("azmail-rules-cannot-run"),
        }
    });
    match built {
        Err(key) => {
            if let Some(page) = s.rules_page.as_mut() {
                page.notice = t(key);
            }
        }
        Ok(proposed) => {
            change(s, info, app, |set| *set = proposed);
            if let Some(page) = s.rules_page.as_mut() {
                page.draft.from.clear();
                page.draft.subject.clear();
            }
        }
    }
}

/// Changes the account's rules with `edit` and writes the file; a file that cannot be read is left alone.
fn change(s: &mut MailApp, info: &mut CallbackInfo, app: RefAny, edit: impl FnOnce(&mut RuleSet)) {
    let Some(page) = s.rules_page.as_mut() else {
        return;
    };
    if page.unreadable.is_some() {
        return;
    }
    edit(&mut page.rules);
    page.notice.clear();
    let (account, json) = (page.account.clone(), page.rules.to_json());
    if let Some(json) = s.rules_writes.offer(&account, json) {
        save(s, info, app, account, json);
    }
}

/// Writes `json` as the rules file of `account` on a Thread.
fn save(s: &MailApp, info: &mut CallbackInfo, app: RefAny, account: String, json: String) {
    spawn_io(
        info,
        app,
        IoJob::SaveRules {
            root: s.root.clone(),
            account_id: account,
            json,
        },
    );
}

/// The write of `account`'s rules is over: what waited is written next; a write that failed is said, and the page
/// shows what the file holds.
pub(crate) fn written(
    s: &mut MailApp,
    info: &mut CallbackInfo,
    app: RefAny,
    account: &str,
    result: Result<(), String>,
) {
    if let Err(why) = &result {
        eprintln!("[azmail] the rules of {account} could not be written: {why}");
        s.notice = t_args("azmail-rules-error-write", &[("why", Arg::from(why.as_str()))]);
    }
    match s.rules_writes.done(account) {
        Some(json) => save(s, info, app, account.to_string(), json),
        None if result.is_err() && s.rules_page.as_ref().is_some_and(|p| p.account == account) => {
            s.rules_page = Some(read_page(s, account));
        }
        None => {}
    }
}

#[cfg(test)]
#[path = "ui_rules_test.rs"]
mod ui_rules_test;
