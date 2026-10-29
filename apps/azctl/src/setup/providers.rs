//! The providers screen: the environment's providers, each a name the operator picks, a provider
//! type and that type's fields; whether each one's secrets are stored, a Change for each secret,
//! and a Remove; and Add: a name, the type from a list (azctl's own types,
//! `azctl::api::provider_types`), and the picked type's fields drawn from its schema (text,
//! number, a choice, a secret). Nothing here names a provider: every type, label and field comes
//! from the schema. A secret field goes to the secrets store, encrypted, as the run's
//! [`azctl::api::SECRET_VAR`], and is never shown back.

use azul::{
    callbacks::{DropDownOnChoiceChangeCallbackType, TextInputOnTextInputCallbackType},
    prelude::*,
    str::String as AzString,
    vec::StringVec,
    widgets::{DropDown, TextInput, TextInputKind},
};

use super::calls::SetupCall;
use super::{
    always, on_setup_field, on_setup_pick, pick, plan_call, refuse, screen_button, screen_primary, secret_field,
    secret_set, status_fetch, stored_badge, submit_call, FieldRef, PickRef, SetupAct, SetupAction, SetupScreen,
    SECRET_VALUE,
};
use crate::l10n::{label, t, t_args, tr, Arg};
use crate::model::{Body, ProviderEntry};
use crate::pages::{Fetch, Filters};
use crate::ui::{card_help, form_row, para, quiet, table, text, tip_words, vcol, Row};
use crate::{ids, look, AzCtl};

/// The screen's id.
pub const ID: &str = "providers";

/// The add's name field.
pub const NAME: &str = "providers.name";
/// The add's type field.
pub const TYPE: &str = "providers.type";
/// The hidden field the add's secret fields travel in: a JSON object of field to value, the run's
/// secret.
pub const SECRETS: &str = "providers.secrets";

/// The field of the add that holds the type's field `name`.
#[must_use]
pub fn field_key(name: &str) -> String {
    format!("providers.field.{name}")
}

static ACTIONS: [SetupAction; 2] = [
    SetupAction {
        label: "setup provider-add",
        words: "azctl-setup-job-provider-add",
        secret: Some(SECRETS),
        long: false,
    },
    SetupAction {
        label: "setup provider-remove",
        words: "azctl-setup-job-provider-remove",
        secret: None,
        long: false,
    },
];

fn fetches(_f: &Filters) -> Vec<Fetch> {
    vec![status_fetch(), Fetch::new("config", &["config", "show"])]
}

/// The providers screen.
#[must_use]
pub fn screen() -> SetupScreen {
    SetupScreen { id: ID, shown: always, fetches, view, act, actions: &ACTIONS }
}

/// The environment's providers as `config show` lists them.
fn providers(s: &AzCtl) -> Vec<(String, ProviderEntry)> {
    match s.doc("config").map(|d| &d.body) {
        Some(Body::Config(c)) => c
            .envs
            .get(s.env_or_dev())
            .map(|e| e.providers.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// The secrets store's name of `provider`'s secret field `field` (`provider-<name>.<field>`, the
/// `file.key` the setup status reports).
#[must_use]
pub fn secret_key(provider: &str, field: &str) -> String {
    format!("provider-{provider}.{field}")
}

/// Whether `name` can name a provider: 1 to 32 of a-z, 0-9 and `-`, not beginning with `-`.
#[must_use]
pub fn name_ok(name: &str) -> bool {
    (1..=32).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !name.starts_with('-')
}

/// The type the add's list shows picked: the field's, else the first.
fn picked_type(s: &AzCtl) -> Option<&'static azctl::api::ProviderType> {
    let types = azctl::api::provider_types();
    let current = s.setup.forms.get(TYPE);
    types.iter().find(|t| t.id == current).or_else(|| types.first()).copied()
}

/// A field of the picked type, its label and placeholder the schema's own words.
fn schema_input(s: &AzCtl, app: &RefAny, f: &azctl::api::FieldSpec, width: f32) -> Dom {
    let key = field_key(f.name);
    let kind = if f.kind == azctl::api::FieldKind::Secret { TextInputKind::Password } else { TextInputKind::Text };
    let shown = if f.kind == azctl::api::FieldKind::Secret { "" } else { s.setup.forms.get(&key) };
    let mut input = TextInput::create()
        .with_text(shown)
        .with_kind(kind)
        .with_accessibility_name(f.label.to_string())
        .with_on_text_input(
            RefAny::new(FieldRef { app: app.clone(), key: key.clone() }),
            on_setup_field as TextInputOnTextInputCallbackType,
        );
    if let Some(d) = f.default {
        input = input.with_placeholder(d.to_string());
    }
    crate::ui::div(look::FIELD)
        .with_child(para(label(f.label), look::FIELD_LABEL))
        .with_child(
            input
                .dom()
                .with_id(ids::id(&format!("setup-providers-field-{}", f.name.replace('_', "-"))))
                .with_css(format!("width: {width}px;")),
        )
}

/// A choice field of the picked type: a list of its values.
fn schema_choice(s: &AzCtl, app: &RefAny, f: &azctl::api::FieldSpec, width: f32) -> Dom {
    let key = field_key(f.name);
    let current = s.setup.forms.get(&key);
    let fallback = f.default.unwrap_or("");
    let selected = f
        .choices
        .iter()
        .position(|c| *c == current)
        .or_else(|| f.choices.iter().position(|c| *c == fallback))
        .unwrap_or(0);
    let words: Vec<AzString> = f.choices.iter().map(|c| AzString::from(*c)).collect();
    crate::ui::div(look::FIELD)
        .with_child(para(label(f.label), look::FIELD_LABEL))
        .with_child(
            DropDown::create(StringVec::from_vec(words))
                .with_selected(selected)
                .with_accessibility_name(f.label.to_string())
                .with_on_choice_change(
                    RefAny::new(PickRef {
                        app: app.clone(),
                        key,
                        values: f.choices.iter().map(|c| (*c).to_string()).collect(),
                    }),
                    on_setup_pick as DropDownOnChoiceChangeCallbackType,
                )
                .dom()
                .with_id(ids::id(&format!("setup-providers-field-{}", f.name.replace('_', "-"))))
                .with_css(format!("width: {width}px;")),
        )
}

/// What a field takes, for its tooltip: its help, and whether it may stay empty.
fn field_words(f: &azctl::api::FieldSpec) -> String {
    let need = if f.required && f.default.is_none() { t("azctl-setup-providers-required") } else { t("azctl-setup-providers-optional") };
    format!("{} ({need})", f.help)
}

fn view(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    col.add_child(quiet(tr("azctl-setup-providers-text")));
    let list = providers(s);
    // the environment's providers
    let mut body = vcol("min-width: 0px;", Vec::new());
    if list.is_empty() {
        body.add_child(quiet(tr("azctl-setup-providers-none")));
    } else {
        let rows = list
            .iter()
            .map(|(name, p)| {
                let schema = p.schema();
                let kind = schema.map_or_else(|| p.kind.clone(), |t| t.label.to_string());
                let fields = p.fields.iter().map(|(k, v)| format!("{k} = {v}")).collect::<Vec<_>>().join(", ");
                let secrets: Vec<&str> = schema
                    .map(|t| {
                        t.fields
                            .iter()
                            .filter(|f| f.kind == azctl::api::FieldKind::Secret)
                            .map(|f| f.name)
                            .collect()
                    })
                    .unwrap_or_default();
                let stored = secrets.iter().all(|f| secret_set(s, &secret_key(name, f)) == Some(true));
                let remove = screen_button(
                    "azctl-setup-providers-remove",
                    &format!("setup-providers-remove-{name}"),
                    app,
                    SetupAct::with(ID, "remove", name.clone()),
                );
                Row {
                    cells: vec![text(name.clone()), text(kind.clone()), text(fields.clone()), stored_badge(stored), remove],
                    pick: None,
                    picked: false,
                    label: format!("{name}, {kind}"),
                    values: vec![name.clone(), kind, fields],
                    menu: Vec::new(),
                }
            })
            .collect();
        body.add_child(table(
            "setup-providers",
            &[
                ("azctl-setup-providers-col-name", 14.0),
                ("azctl-setup-providers-col-type", 26.0),
                ("azctl-setup-providers-col-fields", 32.0),
                ("azctl-setup-providers-col-secrets", 14.0),
                ("", 14.0),
            ],
            rows,
            app,
        ));
    }
    col.add_child(card_help("azctl-setup-providers-list", "azctl-setup-providers-list-tip", Vec::new(), body));

    // each provider's secrets: stored or not, a Change for each
    let mut secrets = Vec::new();
    for (name, p) in &list {
        let Some(t) = p.schema() else { continue };
        for f in t.fields.iter().filter(|f| f.kind == azctl::api::FieldKind::Secret) {
            let key = secret_key(name, f.name);
            let set = secret_set(s, &key) == Some(true);
            let editing = s.setup.open.as_deref() == Some(&format!("{ID}.{key}")[..]);
            let mut cells = vec![tip_words(text(format!("{name}: {}", f.label)), f.help.to_string()), stored_badge(set)];
            if editing {
                cells.push(form_row(vec![
                    secret_field(s, app, SECRET_VALUE, "azctl-setup-providers-secret-value", 260.0),
                    screen_primary(
                        "azctl-setup-secret-save",
                        "setup-providers-secret-save",
                        app,
                        SetupAct::with(ID, "secret-save", key.clone()),
                    ),
                    screen_button("azctl-setup-secret-cancel", "setup-providers-secret-cancel", app, SetupAct::new(ID, "secret-cancel")),
                ]));
            } else {
                let words = if set { "azctl-setup-secret-change" } else { "azctl-setup-secret-enter" };
                cells.push(screen_button(
                    words,
                    &format!("setup-providers-secret-edit-{}", key.replace(['.', '_'], "-")),
                    app,
                    SetupAct::with(ID, "secret-edit", key.clone()),
                ));
            }
            secrets.push(Row {
                cells,
                pick: None,
                picked: false,
                label: key.clone(),
                values: vec![key, String::new()],
                menu: Vec::new(),
            });
        }
    }
    if !secrets.is_empty() {
        col.add_child(card_help(
            "azctl-setup-providers-secrets",
            "azctl-setup-providers-secrets-tip",
            Vec::new(),
            table(
                "setup-providers-secrets",
                &[("azctl-setup-col-secret", 34.0), ("azctl-setup-col-state", 16.0), ("", 50.0)],
                secrets,
                app,
            ),
        ));
    }

    // add a provider: a name, the type from the list, the type's fields from its schema
    let types = azctl::api::provider_types();
    let choices: Vec<(String, String)> = types.iter().map(|t| (t.id.to_string(), t.label.to_string())).collect();
    let mut add = vcol("min-width: 0px;", Vec::new());
    add.add_child(form_row(vec![
        super::field(s, app, NAME, "azctl-setup-providers-name", "dc1", 160.0),
        pick(s, app, TYPE, "azctl-setup-providers-type", &choices, 320.0),
    ]));
    if let Some(t) = picked_type(s) {
        add.add_child(quiet(t.help.to_string()));
        let mut row = Vec::new();
        for f in t.fields {
            let input = if f.kind == azctl::api::FieldKind::Choice {
                schema_choice(s, app, f, 160.0)
            } else {
                schema_input(s, app, f, 220.0)
            };
            row.push(tip_words(input, field_words(f)));
            if row.len() == 3 {
                add.add_child(form_row(std::mem::take(&mut row)));
            }
        }
        if !row.is_empty() {
            add.add_child(form_row(row));
        }
    }
    add.add_child(form_row(vec![screen_primary(
        "azctl-setup-providers-add",
        "setup-providers-add",
        app,
        SetupAct::new(ID, "add"),
    )]));
    col.add_child(card_help("azctl-setup-providers-add-title", "azctl-setup-providers-add-title-tip", Vec::new(), add));
}

/// The add's fields checked against the picked type's schema: the fields that are no secrets
/// and the secrets as a JSON object, or why not (a required field empty).
pub fn add_values(
    t: &azctl::api::ProviderType,
    get: impl Fn(&str) -> String,
) -> Result<(Vec<(String, String)>, String), String> {
    let mut fields = Vec::new();
    let mut secrets = serde_json::Map::new();
    for f in t.fields {
        let v = get(&field_key(f.name)).trim().to_string();
        if v.is_empty() {
            if f.required && f.default.is_none() {
                return Err(t_args("azctl-form-missing", &[("what", Arg::from(f.label))]));
            }
            continue;
        }
        if f.kind == azctl::api::FieldKind::Secret {
            secrets.insert(f.name.to_string(), serde_json::Value::String(v));
        } else {
            fields.push((f.name.to_string(), v));
        }
    }
    Ok((fields, serde_json::Value::Object(secrets).to_string()))
}

fn act(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, a: &SetupAct) {
    match a.action {
        "add" => {
            let name = s.setup.forms.get(NAME).trim().to_string();
            if !name_ok(&name) {
                refuse(s, &t("azctl-setup-providers-bad-name"));
                return;
            }
            let Some(t) = picked_type(s) else { return };
            let forms = s.setup.forms.clone();
            match add_values(t, |k| forms.get(k).to_string()) {
                Ok((fields, secrets)) => {
                    // the run takes the secrets as its own, from the field the change names
                    s.setup.forms.set(SECRETS, &secrets);
                    for f in t.fields.iter().filter(|f| f.kind == azctl::api::FieldKind::Secret) {
                        s.setup.forms.clear(&field_key(f.name));
                    }
                    let call = SetupCall::ProviderAdd { name, kind: t.id.to_string(), fields };
                    submit_call(app, s, info, &call);
                }
                Err(why) => refuse(s, &why),
            }
        }
        "remove" => {
            let call = SetupCall::ProviderRemove { name: a.arg.clone(), dry_run: true };
            plan_call(app, s, info, &call);
        }
        "secret-edit" => {
            s.setup.forms.clear(SECRET_VALUE);
            s.setup.open = Some(format!("{ID}.{}", a.arg));
        }
        "secret-cancel" => {
            s.setup.forms.clear(SECRET_VALUE);
            s.setup.open = None;
        }
        "secret-save" => {
            if s.setup.forms.get(SECRET_VALUE).trim().is_empty() {
                refuse(s, &t("azctl-setup-providers-secret-empty"));
                return;
            }
            s.setup.open = None;
            submit_call(app, s, info, &SetupCall::SecretSet { key: a.arg.clone() });
        }
        _ => {}
    }
}

#[cfg(test)]
#[path = "../tests/setup_providers_tests.rs"]
mod tests;
