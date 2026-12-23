//! File > Options > On-device AI: the rules that sort the mail on this device (`ai-rules.json`, [`crate::ai_run`]).
//!
//! The five rules that come with the app are listed, all off. A person turns on what they want and says how sure the model has
//! to be (the sensitivity). New mail in the Inbox is looked at after each Send / Receive: the words decide where they can, a
//! model only for the rest. The rules are the same for every account: a change is written to the file of each account.
//! Every change is written at once, one write of an account's file at a time ([`crate::writes::Writes`]).
//!
//! A file that cannot be read is left as it is: the page says why and writes nothing until the file is mended.

use azul::{
    callbacks::{CheckBoxOnToggleCallbackType, NumberInputOnValueChangeCallbackType},
    prelude::*,
    str::String as AzString,
    widgets::{CheckBox, CheckBoxState, NumberInput, NumberInputState},
};
use azul_appkit::{
    help::with_help,
    l10n::{self, t, t_args, Arg},
    look::{note, row},
};
use azul_localai::sorter::{builtin_rules, Action, Builtin, Rule, RuleFile};

use crate::{ai_run, spawn_io, with_app, IoJob, MailApp};

/// The page's state.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Page {
    pub(crate) rules: Vec<Rule>,
    /// Why the file cannot be used: nothing is written then.
    pub(crate) unreadable: Option<String>,
}

/// The rules of the first account's file, or the built-in ones (all off) when there is none yet.
pub(crate) fn read_page(s: &MailApp) -> Page {
    let Some(account) = s.accounts.first() else {
        return Page { rules: builtin_rules(), unreadable: None };
    };
    match ai_run::read_rules(&s.root, &account.id) {
        Ok((rules, _notes)) if rules.is_empty() => Page { rules: builtin_rules(), unreadable: None },
        Ok((mut rules, _notes)) => {
            // a rule that came with a later version
            rules.extend(builtin_rules().into_iter().filter(|new| !rules.iter().any(|r| r.id == new.id)).collect::<Vec<_>>());
            Page { rules, unreadable: None }
        }
        Err(why) => Page { rules: Vec::new(), unreadable: Some(why) },
    }
}

/// The key of a built-in rule's name.
fn name_key(builtin: Builtin) -> &'static str {
    match builtin {
        Builtin::Invoice => "azmail-ai-rule-invoice",
        Builtin::Newsletter => "azmail-ai-rule-newsletter",
        Builtin::NeedsReply => "azmail-ai-rule-needs-reply",
        Builtin::Meeting => "azmail-ai-rule-meeting",
        Builtin::Personal => "azmail-ai-rule-personal",
        Builtin::Fraud => "azmail-ai-rule-fraud",
    }
}

/// What a rule's mail gets, in a line.
pub(crate) fn describe(action: &Action) -> String {
    match action {
        Action::Label { name } => t_args("azmail-ai-then-label", &[("name", Arg::from(name.as_str()))]),
        Action::Category { name } => {
            let said = match name.as_str() {
                "primary" => t("azmail-category-primary"),
                "social" => t("azmail-category-social"),
                "promotions" => t("azmail-category-promotions"),
                "updates" => t("azmail-category-updates"),
                "forums" => t("azmail-category-forums"),
                other => other.to_string(),
            };
            t_args("azmail-ai-then-category", &[("name", Arg::from(said))])
        }
        Action::Folder { name } => t_args("azmail-ai-then-folder", &[("name", Arg::from(name.as_str()))]),
        Action::Archive => t("azmail-ai-then-archive"),
        Action::MarkRead => t("azmail-ai-then-read"),
        Action::Suspect => t("azmail-ai-then-suspect"),
    }
}

/// Turns the rule `id` on or off.
pub(crate) fn set_enabled(rules: &mut [Rule], id: &str, on: bool) {
    if let Some(rule) = rules.iter_mut().find(|r| r.id == id) {
        rule.enabled = on;
    }
}

/// Sets the sensitivity of the rule `id`, held between 0 and 100. A number that is no number is 0.
pub(crate) fn set_sensitivity(rules: &mut [Rule], id: &str, value: f64) {
    if let Some(rule) = rules.iter_mut().find(|r| r.id == id) {
        rule.sensitivity = if value.is_nan() { 0 } else { value.round().clamp(0.0, 100.0) as u8 };
    }
}

// ==== The page ====

/// The section's content: the intro and a row for each rule.
pub(crate) fn section(s: &MailApp, app: &RefAny) -> Dom {
    let mut children = vec![with_help(note("azmail-ai-sort-no-model"), "azmail-ai-sort-intro")];
    if s.accounts.is_empty() {
        children.push(note("azmail-ai-sort-no-account"));
        return azul_appkit::pieces::column("", children);
    }
    let Some(page) = s.ai_rules_page.as_ref() else {
        return azul_appkit::pieces::column("", children);
    };
    if let Some(why) = &page.unreadable {
        children.push(note(&t_args("azmail-ai-sort-unreadable", &[("why", Arg::from(why.as_str()))])));
        return azul_appkit::pieces::column("", children);
    }
    for rule in &page.rules {
        children.push(rule_row(rule, app));
    }
    azul_appkit::pieces::column("", children)
}

/// What a row's controls need to find their rule.
struct RuleRef {
    app: RefAny,
    id: String,
}

fn rule_row(rule: &Rule, app: &RefAny) -> Dom {
    let said = match rule.builtin {
        Some(b) => t(name_key(b)),
        None => rule.text.clone(),
    };
    let data = || RefAny::new(RuleRef { app: app.clone(), id: rule.id.clone() });
    let toggle = CheckBox::create(rule.enabled)
        .with_accessibility_name(l10n::label(&said))
        .with_on_toggle(data(), on_toggle as CheckBoxOnToggleCallbackType)
        .dom()
        .with_id(AzString::from(format!("__azmail_ai_rule_{}", rule.id).as_str()));
    let sensitivity = NumberInput::create(f32::from(rule.sensitivity))
        .with_on_value_change(data(), on_sensitivity as NumberInputOnValueChangeCallbackType)
        .dom()
        .with_id(AzString::from(format!("__azmail_ai_sensitivity_{}", rule.id).as_str()));
    Dom::create_div()
        .with_css("display: flex; flex-direction: column; padding: 6px 0px; max-width: 720px; border-bottom: 1px solid system:separator;")
        .with_child(
            Dom::create_div()
                .with_css("display: flex; flex-direction: row; align-items: center;")
                .with_child(toggle)
                .with_child(Dom::create_span_with_text(AzString::from(said)).with_css("flex-grow: 1; margin-left: 8px; min-width: 0px; overflow-wrap: anywhere;")),
        )
        .with_child(note(&describe(&rule.action)))
        .with_child(row("azmail-ai-sensitivity", sensitivity))
}

// ==== Changes ====

/// Changes the rules with `edit` and writes the file of every account; a file that cannot be read is left alone.
fn change(s: &mut MailApp, info: &mut CallbackInfo, app: &RefAny, edit: impl FnOnce(&mut Vec<Rule>)) {
    let Some(page) = s.ai_rules_page.as_mut() else { return };
    if page.unreadable.is_some() {
        return;
    }
    edit(&mut page.rules);
    let json = RuleFile::new(page.rules.clone()).to_json();
    let accounts: Vec<String> = s.accounts.iter().map(|a| a.id.clone()).collect();
    for account in accounts {
        if let Some(json) = s.ai_rules_writes.offer(&account, json.clone()) {
            save(s, info, app.clone(), account, json);
        }
    }
}

fn save(s: &MailApp, info: &mut CallbackInfo, app: RefAny, account: String, json: String) {
    spawn_io(info, app, IoJob::SaveAiRules { root: s.root.clone(), account_id: account, json });
}

/// The write of `account`'s rules is over: what waited is written next; a write that failed is said, and the page shows what the
/// first account's file holds.
pub(crate) fn written(s: &mut MailApp, info: &mut CallbackInfo, app: RefAny, account: &str, result: Result<(), String>) {
    if let Err(why) = &result {
        eprintln!("[azmail] the on-device sorting rules of {account} could not be written: {why}");
        s.notice = t_args("azmail-ai-error-write", &[("why", Arg::from(why.as_str()))]);
    }
    match s.ai_rules_writes.done(account) {
        Some(json) => save(s, info, app, account.to_string(), json),
        None if result.is_err() => s.ai_rules_page = Some(read_page(s)),
        None => {}
    }
}

extern "C" fn on_toggle(mut data: RefAny, mut info: CallbackInfo, state: CheckBoxState) -> Update {
    let Some((mut app, id)) = data.downcast_ref::<RuleRef>().map(|r| (r.app.clone(), r.id.clone())) else {
        return Update::DoNothing;
    };
    with_app(&mut app, |s, app| {
        change(s, &mut info, &app, |rules| set_enabled(rules, &id, state.checked));
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

extern "C" fn on_sensitivity(mut data: RefAny, mut info: CallbackInfo, state: NumberInputState) -> Update {
    let Some((mut app, id)) = data.downcast_ref::<RuleRef>().map(|r| (r.app.clone(), r.id.clone())) else {
        return Update::DoNothing;
    };
    let number = f64::from(state.number);
    with_app(&mut app, |s, app| {
        change(s, &mut info, &app, |rules| set_sensitivity(rules, &id, number));
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

#[cfg(test)]
#[path = "ui_ai_rules_test.rs"]
mod ui_ai_rules_test;
