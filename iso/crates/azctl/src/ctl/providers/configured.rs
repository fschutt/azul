//! An environment's providers: each a name the operator picks, a provider type and that type's
//! fields. The fields that are no secrets live in ctl.toml (`[envs.<env>.providers.<name>]`, the
//! type as `type`), the secret ones in the secrets repo (`<env>/provider-<name>.<field>`), so a
//! page that lists the providers never needs the keychain. `azctl providers add|set|remove` and
//! AzCtl's provider form change them; a command that needs a provider names one (`--provider`) or
//! takes the environment's only one that can do what it needs.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::schema::{self, Capability, FieldKind, ProviderType};
use crate::ctl::config::CtlConfig;
use crate::ctl::out::{self, Action};
use crate::ctl::secrets;
use crate::ctl::target::{Target, TargetKind, Targets};

/// A provider as ctl.toml keeps it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderConfig {
    /// The provider type's id.
    #[serde(rename = "type")]
    pub kind: String,
    /// The fields that are no secrets, by name.
    #[serde(flatten)]
    pub fields: BTreeMap<String, String>,
}

/// A provider of an environment with its type.
#[derive(Debug, Clone)]
pub struct Configured {
    pub name: String,
    pub env: String,
    pub kind: &'static ProviderType,
    pub fields: BTreeMap<String, String>,
}

/// The secrets repo's file of a provider's secret fields (`<env>/provider-<name>.yaml`).
pub fn secrets_file(name: &str) -> String {
    format!("provider-{name}")
}

/// Whether `name` can name a provider: 1 to 32 of a-z, 0-9 and `-`, beginning with a letter or a
/// digit (it becomes a file name and a variable name).
pub fn valid_name(name: &str) -> bool {
    (1..=32).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !name.starts_with('-')
}

impl Configured {
    /// The provider `name` of `env` as `c` configures it; `None` when its type is unknown.
    pub fn of(env: &str, name: &str, c: &ProviderConfig) -> Option<Configured> {
        Some(Configured {
            name: name.to_string(),
            env: env.to_string(),
            kind: schema::type_of(&c.kind)?,
            fields: c.fields.clone(),
        })
    }

    pub fn can(&self, c: Capability) -> bool {
        self.kind.can(c)
    }

    /// A field that is no secret: as configured, else its default; none when neither.
    pub fn field(&self, name: &str) -> Option<String> {
        self.fields
            .get(name)
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .or_else(|| {
                self.kind
                    .field(name)
                    .and_then(|f| f.default)
                    .map(String::from)
            })
    }

    /// A secret field from the secrets repo (or `AZLIN_SECRET_<ENV>_PROVIDER_<NAME>_<FIELD>`).
    pub fn secret(&self, cfg: &CtlConfig, name: &str) -> Option<String> {
        secrets::provider(cfg, &self.env, &secrets_file(&self.name), name)
    }

    /// The secrets repo's path of the secret field `field` (`trial/provider-dc1.token`).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn secret_path(&self, field: &str) -> String {
        format!("{}/{}.{field}", self.env, secrets_file(&self.name))
    }

    /// The error of a call that needs the secret `field` and finds none.
    pub fn missing(&self, field: &str) -> anyhow::Error {
        out::err(
            out::NOT_CONFIGURED,
            format!(
                "provider {}: no {field} (`azctl providers set {} --set {field}=-` reads it from stdin)",
                self.name, self.name
            ),
        )
    }

    /// The error of a field the provider needs and does not have.
    pub fn needs(&self, field: &str) -> anyhow::Error {
        out::err(
            out::NOT_CONFIGURED,
            format!(
                "provider {}: no {field} (`azctl providers set {} --set {field}=<value>`)",
                self.name, self.name
            ),
        )
    }

    /// The adapter of its type: the calls of its API (none: a type without one).
    pub fn adapter(&self) -> Option<&'static dyn super::adapter::Adapter> {
        super::adapters::adapter(self.kind.id)
    }
}

/// The providers of `env` whose type azctl knows, by name.
pub fn of_env(cfg: &CtlConfig, env: &str) -> Vec<Configured> {
    cfg.env_config(env)
        .providers
        .iter()
        .filter_map(|(name, c)| Configured::of(env, name, c))
        .collect()
}

/// The provider `name` of `env`.
pub fn named(cfg: &CtlConfig, env: &str, name: &str) -> anyhow::Result<Configured> {
    let e = cfg.env_config(env);
    let Some(c) = e.providers.get(name) else {
        let known: Vec<&str> = e.providers.keys().map(String::as_str).collect();
        return Err(out::err(
            out::NOT_FOUND,
            format!(
                "no provider {name} in {env} ({}; `azctl providers list`)",
                if known.is_empty() {
                    "it has none".to_string()
                } else {
                    format!("it has {}", known.join(", "))
                }
            ),
        ));
    };
    Configured::of(env, name, c).ok_or_else(|| {
        out::err(
            out::NOT_CONFIGURED,
            format!(
                "provider {name} has the type {:?}, which this azctl does not know (`azctl providers types`)",
                c.kind
            ),
        )
    })
}

/// The providers of `env` that can do `c`.
pub fn able(cfg: &CtlConfig, env: &str, c: Capability) -> Vec<Configured> {
    of_env(cfg, env).into_iter().filter(|p| p.can(c)).collect()
}

/// The provider a command works with: the one `name`d (it must be able to do `c`), else the
/// environment's only one that can.
pub fn pick(
    cfg: &CtlConfig,
    env: &str,
    name: Option<&str>,
    c: Capability,
) -> anyhow::Result<Configured> {
    if let Some(name) = name.map(str::trim).filter(|n| !n.is_empty()) {
        let p = named(cfg, env, name)?;
        if !p.can(c) {
            return Err(out::err(
                out::REFUSED,
                format!(
                    "provider {name} is of type {}, which cannot {}",
                    p.kind.id,
                    c.words()
                ),
            ));
        }
        return Ok(p);
    }
    let mut able = able(cfg, env, c);
    match able.len() {
        1 => Ok(able.remove(0)),
        0 => Err(out::err(
            out::NOT_CONFIGURED,
            format!(
                "no provider of {env} can {} (`azctl providers types` lists the types, `azctl \
                 providers add <name> --type <type>` adds one)",
                c.words()
            ),
        )),
        _ => Err(out::err(
            out::USAGE,
            format!(
                "several providers of {env} can {}: name one with --provider ({})",
                c.words(),
                able.iter()
                    .map(|p| p.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        )),
    }
}

// ---- providers list -----------------------------------------------------------------------------

/// One provider as `providers list` shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderView {
    pub name: String,
    /// Its type's id (as configured, when azctl does not know it).
    #[serde(rename = "type")]
    pub kind: String,
    /// Its type's label; empty for an unknown type.
    pub label: String,
    pub capabilities: Vec<Capability>,
    /// The fields that are no secrets, each with its value or its default.
    pub fields: BTreeMap<String, String>,
    /// The names of its secret fields (their values stay in the secrets repo).
    pub secrets: Vec<String>,
    /// The values each of its choice fields takes (a field that picks one of the provider's
    /// APIs, say), by field.
    pub choices: BTreeMap<String, Vec<String>>,
    /// The required fields it lacks (secrets are not looked at: that needs the keychain).
    pub missing: Vec<String>,
    /// The type is not one this azctl knows.
    pub unknown_type: bool,
}

/// `azctl providers list`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ListDoc {
    pub env: String,
    pub providers: Vec<ProviderView>,
}

pub fn view(name: &str, c: &ProviderConfig) -> ProviderView {
    let Some(t) = schema::type_of(&c.kind) else {
        return ProviderView {
            name: name.to_string(),
            kind: c.kind.clone(),
            label: String::new(),
            capabilities: Vec::new(),
            fields: c.fields.clone(),
            secrets: Vec::new(),
            choices: BTreeMap::new(),
            missing: Vec::new(),
            unknown_type: true,
        };
    };
    let mut fields = BTreeMap::new();
    let mut secrets = Vec::new();
    let mut choices = BTreeMap::new();
    let mut missing = Vec::new();
    for f in t.fields {
        if f.kind == FieldKind::Secret {
            secrets.push(f.name.to_string());
            continue;
        }
        if f.kind == FieldKind::Choice {
            choices.insert(
                f.name.to_string(),
                f.choices.iter().map(|c| c.to_string()).collect(),
            );
        }
        let v = c
            .fields
            .get(f.name)
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .or_else(|| f.default.map(String::from));
        match v {
            Some(v) => {
                fields.insert(f.name.to_string(), v);
            }
            None if f.required => missing.push(f.name.to_string()),
            None => {}
        }
    }
    ProviderView {
        name: name.to_string(),
        kind: t.id.to_string(),
        label: t.label.to_string(),
        capabilities: t.capabilities.to_vec(),
        fields,
        secrets,
        choices,
        missing,
        unknown_type: false,
    }
}

pub fn list_doc(cfg: &CtlConfig, env: &str) -> ListDoc {
    ListDoc {
        env: env.to_string(),
        providers: cfg
            .env_config(env)
            .providers
            .iter()
            .map(|(n, c)| view(n, c))
            .collect(),
    }
}

pub fn list_text(d: &ListDoc) -> String {
    if d.providers.is_empty() {
        return format!(
            "{} has no providers (`azctl providers types`, then `azctl providers add <name> --type <type> --set field=value ...`)\n",
            d.env
        );
    }
    let mut out = String::new();
    for p in &d.providers {
        out.push_str(&format!(
            "{} ({}{})\n",
            p.name,
            p.kind,
            if p.unknown_type {
                ", a type this azctl does not know"
            } else {
                ""
            }
        ));
        for (k, v) in &p.fields {
            out.push_str(&format!("  {k} = {v}\n"));
        }
        for s in &p.secrets {
            out.push_str(&format!("  {s}: in the secrets repo\n"));
        }
        if !p.missing.is_empty() {
            out.push_str(&format!("  missing: {}\n", p.missing.join(", ")));
        }
    }
    out
}

// ---- providers add / set / remove ---------------------------------------------------------------

/// `--set field=value` as (field, value); `field=-` keeps `-` (the caller reads a secret from
/// stdin for it).
pub fn parse_sets(sets: &[String]) -> anyhow::Result<BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    for s in sets {
        let Some((k, v)) = s.split_once('=') else {
            return Err(out::err(
                out::USAGE,
                format!("--set {s}: write field=value"),
            ));
        };
        let k = k.trim();
        if k.is_empty() {
            return Err(out::err(out::USAGE, format!("--set {s}: no field name")));
        }
        if out.insert(k.to_string(), v.to_string()).is_some() {
            return Err(out::err(out::USAGE, format!("--set {k} twice")));
        }
    }
    Ok(out)
}

/// `--set field=value` of the command line for a provider of type `kind`: a secret field's
/// value `-` is read from stdin, one given on the command line is warned about
/// ([`crate::ctl::config::secret_arg`]).
pub fn read_values(kind: &str, sets: &[String]) -> anyhow::Result<BTreeMap<String, String>> {
    let mut values = parse_sets(sets)?;
    let Some(t) = schema::type_of(kind) else {
        return Ok(values);
    };
    for (k, v) in values.iter_mut() {
        if t.field(k).is_some_and(|f| f.kind == FieldKind::Secret) {
            *v = crate::ctl::config::secret_arg(v, &format!("--set {k}"))?;
        }
    }
    Ok(values)
}

/// Whether `values` fit `t`: every field one of its fields with a value of its kind and, when
/// `complete`, every required field without a default given.
pub fn check(
    t: &ProviderType,
    values: &BTreeMap<String, String>,
    complete: bool,
) -> Result<(), String> {
    for (k, v) in values {
        let Some(f) = t.field(k) else {
            let names: Vec<&str> = t.fields.iter().map(|f| f.name).collect();
            return Err(format!(
                "the type {} has no field {k} (its fields: {})",
                t.id,
                if names.is_empty() {
                    "none".to_string()
                } else {
                    names.join(", ")
                }
            ));
        };
        f.check(v)?;
    }
    if complete {
        let lacking: Vec<&str> = t
            .fields
            .iter()
            .filter(|f| f.required && f.default.is_none())
            .filter(|f| values.get(f.name).is_none_or(|v| v.trim().is_empty()))
            .map(|f| f.name)
            .collect();
        if !lacking.is_empty() {
            return Err(format!(
                "a provider of type {} needs {} (--set field=value; a secret as field=- from stdin)",
                t.id,
                lacking.join(", ")
            ));
        }
    }
    Ok(())
}

/// What `values` change: the fields that go to ctl.toml and the secrets that go to the secrets
/// repo (`(field, value)`), split by the type's schema.
fn split(
    t: &ProviderType,
    values: &BTreeMap<String, String>,
) -> (BTreeMap<String, String>, Vec<(String, String)>) {
    let mut plain = BTreeMap::new();
    let mut secret = Vec::new();
    for (k, v) in values {
        match t.field(k).map(|f| f.kind) {
            Some(FieldKind::Secret) => secret.push((k.clone(), v.clone())),
            _ => {
                plain.insert(k.clone(), v.trim().to_string());
            }
        }
    }
    (plain, secret)
}

/// The steps of a change: ctl.toml, then each secret into the secrets repo (by name only).
fn steps(
    env: &str,
    name: &str,
    plain: &BTreeMap<String, String>,
    secret: &[(String, String)],
) -> Vec<String> {
    let mut steps = vec![format!(
        "ctl.toml [envs.{env}.providers.{name}]{}",
        if plain.is_empty() {
            String::new()
        } else {
            format!(
                ": {}",
                plain
                    .iter()
                    .map(|(k, v)| format!("{k} = {v}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
    )];
    for (k, _) in secret {
        steps.push(format!(
            "the secrets repo: {env}/{}.{k} (encrypted, never shown again)",
            secrets_file(name)
        ));
    }
    steps
}

/// `providers add <name> --type <type> --set ...`: the plan (`dry_run`), or the provider added to
/// `cfg` (saved) with its secrets in the secrets repo. `values` hold the secrets too, already read.
pub fn add(
    cfg: &mut CtlConfig,
    env: &str,
    name: &str,
    kind: &str,
    values: &BTreeMap<String, String>,
    dry_run: bool,
) -> anyhow::Result<Action> {
    if !valid_name(name) {
        return Err(out::err(
            out::USAGE,
            format!("{name:?} is no provider name: 1 to 32 of a-z, 0-9 and -"),
        ));
    }
    let t = schema::type_of(kind).ok_or_else(|| {
        let ids: Vec<&str> = schema::types().iter().map(|t| t.id).collect();
        out::err(
            out::USAGE,
            format!("no provider type {kind:?} (the types: {})", ids.join(", ")),
        )
    })?;
    if cfg.env_config(env).providers.contains_key(name) {
        return Err(out::err(
            out::REFUSED,
            format!(
                "{env} has a provider {name} already (`azctl providers set {name}` changes it)"
            ),
        ));
    }
    check(t, values, true).map_err(|m| out::err(out::USAGE, m))?;
    let (plain, secret) = split(t, values);
    let mut a = Action::new(
        "providers add",
        dry_run,
        format!("Add the provider {name} ({}) to {env}", t.label),
    );
    a.steps = steps(env, name, &plain, &secret);
    a.details = json!({
        "name": name,
        "type": t.id,
        "fields": plain,
        "secrets": secret.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>(),
    });
    if dry_run {
        return Ok(a);
    }
    // the secrets first: a provider in ctl.toml without its secrets would fail every call
    for (k, v) in &secret {
        secrets::set(cfg, &format!("{env}/{}.{k}", secrets_file(name)), v)?;
    }
    cfg.envs
        .entry(env.to_string())
        .or_default()
        .providers
        .insert(
            name.to_string(),
            ProviderConfig {
                kind: t.id.to_string(),
                fields: plain,
            },
        );
    cfg.save()?;
    a.finish(json!({ "name": name, "type": t.id }));
    Ok(a)
}

/// `providers set <name> --set ...`: fields changed (an empty value clears a field that is no
/// secret), secrets stored anew.
pub fn set(
    cfg: &mut CtlConfig,
    env: &str,
    name: &str,
    values: &BTreeMap<String, String>,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let p = named(cfg, env, name)?;
    if values.is_empty() {
        return Err(out::err(out::USAGE, "nothing to change: --set field=value"));
    }
    check(p.kind, values, false).map_err(|m| out::err(out::USAGE, m))?;
    let (plain, secret) = split(p.kind, values);
    let mut a = Action::new(
        "providers set",
        dry_run,
        format!("Change the provider {name} ({}) of {env}", p.kind.label),
    );
    a.steps = steps(env, name, &plain, &secret);
    a.details = json!({
        "name": name,
        "type": p.kind.id,
        "fields": plain,
        "secrets": secret.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>(),
    });
    if dry_run {
        return Ok(a);
    }
    for (k, v) in &secret {
        secrets::set(cfg, &format!("{env}/{}.{k}", secrets_file(name)), v)?;
    }
    if let Some(c) = cfg
        .envs
        .get_mut(env)
        .and_then(|e| e.providers.get_mut(name))
    {
        for (k, v) in plain {
            if v.is_empty() {
                c.fields.remove(&k);
            } else {
                c.fields.insert(k, v);
            }
        }
    }
    cfg.save()?;
    a.finish(json!({ "name": name }));
    Ok(a)
}

/// `providers remove <name>`: out of ctl.toml; its secrets stay in the secrets repo (another
/// computer may still use them; `azctl secrets edit` removes them).
pub fn remove(cfg: &mut CtlConfig, env: &str, name: &str, dry_run: bool) -> anyhow::Result<Action> {
    if !cfg.env_config(env).providers.contains_key(name) {
        return Err(out::err(
            out::NOT_FOUND,
            format!("no provider {name} in {env} (`azctl providers list`)"),
        ));
    }
    let mut a = Action::destructive(
        "providers remove",
        dry_run,
        format!("Remove the provider {name} from {env}"),
        Targets::one(Target::own(
            TargetKind::Provider,
            format!("the provider {name} of {env} in ctl.toml"),
        )),
    );
    a.steps
        .push(format!("ctl.toml: [envs.{env}.providers.{name}] removed"));
    a.steps.push(format!(
        "kept: its secrets in the secrets repo ({env}/{}.yaml; `azctl secrets edit` removes them)",
        secrets_file(name)
    ));
    a.details = json!({ "name": name });
    if dry_run {
        return Ok(a);
    }
    if let Some(e) = cfg.envs.get_mut(env) {
        e.providers.remove(name);
    }
    cfg.save()?;
    a.finish(json!({ "name": name }));
    Ok(a)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ctl::config::EnvConfig;

    fn cfg_with(name: &str, kind: &str, fields: &[(&str, &str)]) -> CtlConfig {
        let mut e = EnvConfig::default();
        e.providers.insert(
            name.to_string(),
            ProviderConfig {
                kind: kind.to_string(),
                fields: fields
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect(),
            },
        );
        let mut cfg = CtlConfig::default();
        cfg.envs.insert("trial".to_string(), e);
        cfg
    }

    fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn a_provider_is_a_name_a_type_and_the_type_s_fields_in_ctl_toml() {
        let cfg = cfg_with(
            "bucket1",
            "s3-compatible",
            &[
                ("endpoint", "https://s3.example"),
                ("bucket", "b"),
                ("access_key", "k"),
            ],
        );
        let text = toml::to_string_pretty(&cfg).unwrap();
        assert!(text.contains("[envs.trial.providers.bucket1]"), "{text}");
        assert!(text.contains("type = \"s3-compatible\""), "{text}");
        assert!(text.contains("endpoint = \"https://s3.example\""), "{text}");
        let back: CtlConfig = toml::from_str(&text).unwrap();
        assert_eq!(
            back.env_config("trial").providers,
            cfg.env_config("trial").providers
        );
        let p = named(&cfg, "trial", "bucket1").unwrap();
        assert_eq!(p.kind.id, "s3-compatible");
        assert_eq!(p.field("bucket").as_deref(), Some("b"));
        assert_eq!(
            p.secret_path("secret_key"),
            "trial/provider-bucket1.secret_key"
        );
    }

    #[test]
    fn a_command_takes_the_only_provider_that_can_or_asks_for_one() {
        let mut cfg = cfg_with("hand", "manual", &[]);
        let e = pick(&cfg, "trial", None, Capability::ObjectStorage).unwrap_err();
        assert_eq!(out::kind_of(&e), out::NOT_CONFIGURED);
        assert!(format!("{e:#}").contains("providers add"), "{e:#}");
        let e = pick(&cfg, "trial", Some("hand"), Capability::ObjectStorage).unwrap_err();
        assert_eq!(out::kind_of(&e), out::REFUSED);
        let s3 = || ProviderConfig {
            kind: "s3-compatible".into(),
            fields: BTreeMap::new(),
        };
        let e = cfg.envs.get_mut("trial").unwrap();
        e.providers.insert("one".into(), s3());
        assert_eq!(
            pick(&cfg, "trial", None, Capability::ObjectStorage)
                .unwrap()
                .name,
            "one"
        );
        cfg.envs
            .get_mut("trial")
            .unwrap()
            .providers
            .insert("two".into(), s3());
        let e = pick(&cfg, "trial", None, Capability::ObjectStorage).unwrap_err();
        assert_eq!(out::kind_of(&e), out::USAGE);
        assert!(format!("{e:#}").contains("one, two"), "{e:#}");
        assert_eq!(
            pick(&cfg, "trial", Some("two"), Capability::ObjectStorage)
                .unwrap()
                .name,
            "two"
        );
        assert_eq!(
            out::kind_of(&named(&cfg, "trial", "three").unwrap_err()),
            out::NOT_FOUND
        );
    }

    #[test]
    fn the_values_are_checked_against_the_type_s_schema() {
        let t = schema::type_of("s3-compatible").unwrap();
        let all = map(&[
            ("endpoint", "https://s3.example"),
            ("bucket", "b"),
            ("access_key", "k"),
            ("secret_key", "s"),
        ]);
        assert!(check(t, &all, true).is_ok());
        let e = check(t, &map(&[("endpoint", "https://s3.example")]), true).unwrap_err();
        assert!(e.contains("bucket, access_key, secret_key"), "{e}");
        assert!(
            check(t, &map(&[("bucket", "c")]), false).is_ok(),
            "a change names some fields"
        );
        let e = check(t, &map(&[("colour", "red")]), false).unwrap_err();
        assert!(
            e.contains("no field colour") && e.contains("endpoint"),
            "{e}"
        );
        let (plain, secret) = split(t, &all);
        assert!(
            !plain.contains_key("secret_key"),
            "a secret never goes to ctl.toml"
        );
        assert_eq!(secret, vec![("secret_key".to_string(), "s".to_string())]);
    }

    #[test]
    fn the_list_shows_fields_and_names_secrets_without_reading_them() {
        let cfg = cfg_with(
            "bucket1",
            "s3-compatible",
            &[("endpoint", "https://s3.example")],
        );
        let d = list_doc(&cfg, "trial");
        let p = &d.providers[0];
        assert_eq!(p.kind, "s3-compatible");
        assert_eq!(
            p.fields.get("endpoint").map(String::as_str),
            Some("https://s3.example")
        );
        assert_eq!(p.secrets, vec!["secret_key".to_string()]);
        assert_eq!(
            p.missing,
            vec!["bucket".to_string(), "access_key".to_string()]
        );
        let odd = view(
            "x",
            &ProviderConfig {
                kind: "nope".into(),
                fields: BTreeMap::new(),
            },
        );
        assert!(odd.unknown_type);
        assert!(list_text(&d).contains("secret_key: in the secrets repo"));
    }

    #[test]
    fn a_plan_changes_nothing_and_a_name_is_checked() {
        let mut cfg = CtlConfig::default();
        let values = map(&[("portal", "https://portal.example")]);
        let a = add(&mut cfg, "trial", "dc1", "manual", &values, true).unwrap();
        assert!(a.dry_run && !a.done);
        assert!(cfg.env_config("trial").providers.is_empty());
        assert!(
            a.steps[0].contains("portal = https://portal.example"),
            "{:?}",
            a.steps
        );
        for bad in ["", "Dc1", "-x", "a b", &"x".repeat(33)] {
            assert!(!valid_name(bad), "{bad:?}");
            assert!(add(&mut cfg, "trial", bad, "manual", &values, true).is_err());
        }
        assert!(valid_name("dc-1"));
        let e = add(&mut cfg, "trial", "dc1", "nope", &values, true).unwrap_err();
        assert!(
            format!("{e:#}").contains("manual"),
            "the types are named: {e:#}"
        );
        assert_eq!(
            parse_sets(&["a=1".into(), "b=x=y".into()]).unwrap(),
            map(&[("a", "1"), ("b", "x=y")])
        );
        assert!(parse_sets(&["a".into()]).is_err());
        assert!(parse_sets(&["a=1".into(), "a=2".into()]).is_err());
    }
}
