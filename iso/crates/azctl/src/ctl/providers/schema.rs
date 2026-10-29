//! What a provider can be: its type. A type is a schema (its fields: a name, a label, a kind, whether
//! it is required, a sentence of help) and the capabilities azctl uses it for. A type whose provider
//! has an API azctl calls has an adapter of its own (`adapters/`, the only modules that name a
//! provider); a type without one (servers installed by hand, an S3-compatible bucket) has fields
//! only. AzCtl renders a provider's form from the schema; `azctl providers types` prints it.

use serde::{Deserialize, Serialize};

/// How a field is entered and kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FieldKind {
    /// Plain text, kept in ctl.toml.
    Text,
    /// A password, token or key: kept in the secrets repo, encrypted, never shown back.
    Secret,
    /// A whole number, kept in ctl.toml.
    Number,
    /// One of [`FieldSpec::choices`], kept in ctl.toml.
    Choice,
}

/// One field of a provider type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct FieldSpec {
    /// Its key (`token`, `endpoint`): `--set <name>=<value>`, the key in ctl.toml or the secrets repo.
    pub name: &'static str,
    /// Its name on screen.
    pub label: &'static str,
    pub kind: FieldKind,
    /// A provider of the type is not complete without it.
    pub required: bool,
    /// The value when none is set (never for a secret).
    pub default: Option<&'static str>,
    /// A choice's values.
    pub choices: &'static [&'static str],
    /// What it is and where the operator finds it, a full sentence.
    pub help: &'static str,
}

impl FieldSpec {
    /// A required text field.
    pub const fn text(name: &'static str, label: &'static str, help: &'static str) -> FieldSpec {
        FieldSpec {
            name,
            label,
            kind: FieldKind::Text,
            required: true,
            default: None,
            choices: &[],
            help,
        }
    }

    /// A required secret field.
    pub const fn secret(name: &'static str, label: &'static str, help: &'static str) -> FieldSpec {
        FieldSpec {
            kind: FieldKind::Secret,
            ..FieldSpec::text(name, label, help)
        }
    }

    /// A required whole number.
    pub const fn number(name: &'static str, label: &'static str, help: &'static str) -> FieldSpec {
        FieldSpec {
            kind: FieldKind::Number,
            ..FieldSpec::text(name, label, help)
        }
    }

    /// One of `choices`, the first unless [`FieldSpec::or`] names another.
    pub const fn choice(
        name: &'static str,
        label: &'static str,
        choices: &'static [&'static str],
        help: &'static str,
    ) -> FieldSpec {
        FieldSpec {
            kind: FieldKind::Choice,
            choices,
            default: match choices.first() {
                Some(c) => Some(*c),
                None => None,
            },
            ..FieldSpec::text(name, label, help)
        }
    }

    /// The field may stay empty.
    pub const fn optional(self) -> FieldSpec {
        FieldSpec {
            required: false,
            ..self
        }
    }

    /// The field's value when none is set.
    pub const fn or(self, default: &'static str) -> FieldSpec {
        FieldSpec {
            default: Some(default),
            ..self
        }
    }

    /// Whether `value` is one this field takes (a choice one of its values, a number a number);
    /// why not when it is not.
    pub fn check(&self, value: &str) -> Result<(), String> {
        let v = value.trim();
        match self.kind {
            FieldKind::Number if !v.is_empty() && v.parse::<u64>().is_err() => {
                Err(format!("{} is a whole number, not {value:?}", self.name))
            }
            FieldKind::Choice if !v.is_empty() && !self.choices.contains(&v) => Err(format!(
                "{} is one of {}, not {value:?}",
                self.name,
                self.choices.join(", ")
            )),
            _ => Ok(()),
        }
    }
}

/// What azctl does through a provider of a type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Capability {
    /// Its servers are listed next to the nodes (`providers status`, the firewalls, the
    /// datacenters), booted into a rescue system and reset (`node provision`, `node reset`).
    Servers,
    /// New servers are ordered through its API (`block order`).
    Order,
    /// New virtual servers are created through its API (`node provision --create`, `overflow up`).
    Create,
    /// A firewall in front of its servers (`firewall sync`, `firewall status`).
    Firewall,
    /// The reverse DNS of its servers' addresses (`dns rdns`).
    ReverseDns,
    /// The costs of its servers (`finance costs`).
    Costs,
    /// DNS zones: the failover domain's node records and DNS-01 challenges (`lb sync`, `cert
    /// issue --failover`, `dns check`).
    Dns,
    /// An S3 bucket: the overflow block's chunks (`overflow up`).
    ObjectStorage,
}

impl Capability {
    /// What it lets azctl do, for an error that finds no provider able to.
    pub fn words(self) -> &'static str {
        match self {
            Capability::Servers => "list, rescue and reset servers",
            Capability::Order => "order servers",
            Capability::Create => "create virtual servers",
            Capability::Firewall => "put a firewall in front of its servers",
            Capability::ReverseDns => "set reverse DNS",
            Capability::Costs => "price its servers",
            Capability::Dns => "keep DNS records",
            Capability::ObjectStorage => "store objects (S3)",
        }
    }
}

/// A provider type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ProviderType {
    /// `--type <id>`, `type = "<id>"` in ctl.toml.
    pub id: &'static str,
    /// Its name in the type list.
    pub label: &'static str,
    /// What a provider of the type is, a sentence or two.
    pub help: &'static str,
    pub capabilities: &'static [Capability],
    pub fields: &'static [FieldSpec],
}

impl ProviderType {
    pub fn can(&self, c: Capability) -> bool {
        self.capabilities.contains(&c)
    }

    pub fn field(&self, name: &str) -> Option<&'static FieldSpec> {
        self.fields.iter().find(|f| f.name == name)
    }
}

/// Servers rented or owned and installed by hand: no API, so azctl only records them.
pub const MANUAL: ProviderType = ProviderType {
    id: "manual",
    label: "Installed by hand (no API)",
    help: "Servers you rent or own and install by hand: you order them yourself, `server add` \
           records each one and writes its boot instructions. azctl calls nothing.",
    capabilities: &[],
    fields: &[
        FieldSpec::text(
            "portal",
            "Customer portal",
            "Where you manage the rental (an address), for the runbooks.",
        )
        .optional(),
        FieldSpec::text(
            "support",
            "Support contact",
            "How to reach the provider's support for a disk swap or a lost server (mail or phone).",
        )
        .optional(),
    ],
};

/// A bucket at any service that speaks S3.
pub const S3_COMPATIBLE: ProviderType = ProviderType {
    id: "s3-compatible",
    label: "S3-compatible object storage",
    help: "A bucket at any service that speaks S3: the overflow block keeps its chunks there \
           (`overflow up`).",
    capabilities: &[Capability::ObjectStorage],
    fields: &[
        FieldSpec::text(
            "endpoint",
            "Endpoint",
            "The service's S3 address for the bucket's region, https://...",
        ),
        FieldSpec::text(
            "bucket",
            "Bucket",
            "The bucket the chunks go to; create it at the service first.",
        ),
        FieldSpec::text(
            "access_key",
            "Access key ID",
            "The id of an application key that may read and write the bucket.",
        ),
        FieldSpec::secret(
            "secret_key",
            "Secret access key",
            "The key's secret, shown once when the key is made; stored encrypted.",
        ),
    ],
};

/// Every provider type, in the order the type list shows them: by hand first, then the types with
/// an API, then storage.
pub fn types() -> Vec<&'static ProviderType> {
    let mut v: Vec<&'static ProviderType> = vec![&MANUAL];
    v.extend(super::adapters::TYPES.iter().copied());
    v.push(&S3_COMPATIBLE);
    v
}

/// The type `id`.
pub fn type_of(id: &str) -> Option<&'static ProviderType> {
    types().into_iter().find(|t| t.id == id.trim())
}

/// `azctl providers types`.
#[derive(Debug, Clone, Serialize)]
pub struct TypesDoc {
    pub types: Vec<&'static ProviderType>,
}

pub fn types_doc() -> TypesDoc {
    TypesDoc { types: types() }
}

/// `providers types` as text: each type, what it does, its fields.
pub fn types_text(d: &TypesDoc) -> String {
    let mut out = String::new();
    for t in &d.types {
        out.push_str(&format!("{} - {}\n  {}\n", t.id, t.label, t.help));
        if !t.capabilities.is_empty() {
            let can: Vec<&str> = t.capabilities.iter().map(|c| c.words()).collect();
            out.push_str(&format!("  azctl can: {}\n", can.join("; ")));
        }
        for f in t.fields {
            let kind = match f.kind {
                FieldKind::Text => "text".to_string(),
                FieldKind::Secret => "secret".to_string(),
                FieldKind::Number => "number".to_string(),
                FieldKind::Choice => f.choices.join("|"),
            };
            out.push_str(&format!(
                "    {:<14} {:<8} {}{}{}\n",
                f.name,
                kind,
                if f.required { "" } else { "(optional) " },
                f.help,
                f.default
                    .map(|d| format!(" Default: {d}."))
                    .unwrap_or_default()
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_type_has_a_unique_id_and_unique_field_names_and_no_secret_has_a_default() {
        let all = types();
        let mut ids: Vec<&str> = all.iter().map(|t| t.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), all.len(), "{ids:?}");
        for t in &all {
            assert!(
                t.id.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
                "{}",
                t.id
            );
            let mut names: Vec<&str> = t.fields.iter().map(|f| f.name).collect();
            names.sort_unstable();
            names.dedup();
            assert_eq!(names.len(), t.fields.len(), "{}", t.id);
            for f in t.fields {
                assert!(
                    !(f.kind == FieldKind::Secret && f.default.is_some()),
                    "{}.{}",
                    t.id,
                    f.name
                );
                assert!(
                    f.help.ends_with('.'),
                    "{}.{}: a full sentence",
                    t.id,
                    f.name
                );
                if f.kind == FieldKind::Choice {
                    assert!(!f.choices.is_empty(), "{}.{}", t.id, f.name);
                }
            }
        }
        assert_eq!(all.first().map(|t| t.id), Some("manual"));
    }

    #[test]
    fn a_field_takes_only_values_of_its_kind() {
        let n = FieldSpec::number("port", "Port", "The port.");
        assert!(n.check("22").is_ok());
        assert!(n.check("").is_ok(), "empty: the default or nothing");
        assert!(n.check("ssh").is_err());
        let c = FieldSpec::choice("api", "API", &["one", "two"], "Which.");
        assert_eq!(c.default, Some("one"));
        assert!(c.check("two").is_ok());
        assert!(c.check("three").unwrap_err().contains("one, two"));
        assert_eq!(c.or("two").default, Some("two"));
        assert!(!FieldSpec::text("a", "A", "A.").optional().required);
    }

    #[test]
    fn the_type_list_reads_as_json_with_each_type_s_fields() {
        let v = serde_json::to_value(types_doc()).unwrap();
        let manual = &v["types"][0];
        assert_eq!(manual["id"], "manual");
        assert_eq!(manual["capabilities"], serde_json::json!([]));
        let s3 = v["types"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["id"] == "s3-compatible")
            .unwrap();
        assert_eq!(s3["capabilities"], serde_json::json!(["object-storage"]));
        let secret = s3["fields"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["name"] == "secret_key")
            .unwrap();
        assert_eq!(secret["kind"], "secret");
        assert_eq!(secret["required"], true);
        assert!(types_text(&types_doc()).contains("s3-compatible - "));
    }
}
