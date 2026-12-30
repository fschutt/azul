//! What a provider can be: its type. A type is a schema (its fields: a name, a label, a kind, whether
//! it is required, a sentence of help) and the capabilities azctl uses it for. A type whose provider
//! has an API azctl calls has an adapter of its own (`adapters/`, the only modules that name a
//! provider); a type without one (servers installed by hand, an S3-compatible bucket) has fields
//! only. AzCtl renders a provider's form from the schema; `azctl providers types` prints it.

use serde::{Deserialize, Serialize};
use serde_json::Value;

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
    /// A database of the control plane's set (`ctl`, `ops`, `accounts`, `biz`): where it is and AzCtl's own token of it (`db check-scope`).
    Database,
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
            Capability::Database => "reach a database of the control plane's set",
        }
    }
}

/// How an API cuts a list into pages (RF30 4b, class N): what a reader of a list asks for to get
/// all of it. A type states it in its table ([`ProviderType::pager`]); [`super::Api::list`] takes it
/// from there, and no reader guesses one from a provider's name or takes the first page for the
/// list. The pages are asked for with `page=N` after the first, which the caller's path ends in
/// (with its own `per_page`, when the API takes one).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pager {
    /// One answer holds the whole list.
    None,
    /// The answer's `meta.pagination` names the pages (`next_page`, else `last_page`).
    Meta,
    /// The answer's `result_info` names the pages (`total_pages`, else `total_count` over
    /// `per_page`).
    ResultInfo,
}

impl Pager {
    /// Whether the answer carries the pagination its pager reads at all (`meta.pagination`,
    /// `result_info`). An answer with none says nothing about whether it is the last page
    /// (X-DELTA-OPS-CMD-24): [`super::Api::list`] takes it for the last only when the page is not
    /// full.
    #[must_use]
    pub fn names_pages(self, answer: &Value) -> bool {
        match self {
            Pager::None => true,
            Pager::Meta => answer["meta"]["pagination"].is_object(),
            Pager::ResultInfo => answer["result_info"].is_object(),
        }
    }

    /// The page after `page` (the first is 1) of a list the API answered as `answer`; none at the
    /// last one. `Err` when the answer is of another page than the one asked for: an API that
    /// ignores `page` answers the first for ever, and a reader that took it would read one page
    /// as many.
    pub fn next(self, answer: &Value, page: u32) -> Result<Option<u32>, String> {
        let (named, next, last) = match self {
            Pager::None => return Ok(None),
            Pager::Meta => {
                let p = &answer["meta"]["pagination"];
                (
                    p["page"].as_u64(),
                    p["next_page"].as_u64(),
                    p["last_page"].as_u64(),
                )
            }
            Pager::ResultInfo => {
                let r = &answer["result_info"];
                let by_count = match (r["total_count"].as_u64(), r["per_page"].as_u64()) {
                    (Some(total), Some(per)) if per > 0 => Some(total.div_ceil(per)),
                    _ => None,
                };
                (
                    r["page"].as_u64(),
                    None,
                    r["total_pages"].as_u64().or(by_count),
                )
            }
        };
        let this = u64::from(page);
        if let Some(n) = named.filter(|n| *n != this) {
            return Err(format!("asked for page {page}, the answer is page {n}"));
        }
        let after = match (next, last) {
            // the answer names the next page
            (Some(n), _) => Some(n).filter(|n| *n > this),
            // or the last, and this is not it
            (None, Some(last)) if last > this => Some(this + 1),
            _ => None,
        };
        match after {
            None => Ok(None),
            Some(n) => u32::try_from(n)
                .map(Some)
                .map_err(|_| format!("page {n} is out of range")),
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
    /// How its API pages a list: what [`super::Api::list`] asks for. Not part of the type list's
    /// document (`providers types`): the readers use it, nobody is shown it.
    #[serde(skip)]
    pub pager: Pager,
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
    pager: Pager::None,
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
    pager: Pager::None,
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

/// A database of the control plane's set at Turso Cloud (ARCH29 9.12.3): `ops`, `accounts` or `biz`; `ctl` is the environment's own Turso URL and token.
pub const TURSO_DATABASE: ProviderType = ProviderType {
    id: "turso-database",
    label: "Turso database",
    help: "One database of the control plane's set at Turso Cloud: where it is and AzCtl's own full-access token of it. \
           `Make and check the databases` makes the three new ones and fills this in; `azctl db check-scope` tries every \
           token on every database it must not open.",
    capabilities: &[Capability::Database],
    pager: Pager::None,
    fields: &[
        FieldSpec::choice(
            "database",
            "Database",
            &["rel", "ops", "accounts", "biz", "fleet", "tele", "bulk"],
            "Which database of the set this is.",
        ),
        FieldSpec::text(
            "url",
            "Address",
            "libsql://<name>-<org>.turso.io, as `turso db show --url` says.",
        ),
        FieldSpec::secret(
            "token",
            "AzCtl's token",
            "A full-access database token of THIS database only (never a group token); stored encrypted.",
        ),
    ],
};

/// A database of the control plane's set served by a self-hosted sqld (or the local stand-in): its own process and its own key.
pub const SQLD_DATABASE: ProviderType = ProviderType {
    id: "sqld-database",
    label: "sqld database",
    help: "One database of the control plane's set served by a self-hosted sqld: a process of its own with its own \
           `--auth-jwt-key-file`, never a namespace of another database.",
    capabilities: &[Capability::Database],
    pager: Pager::None,
    fields: &[
        FieldSpec::choice(
            "database",
            "Database",
            &["rel", "ops", "accounts", "biz", "fleet", "tele", "bulk"],
            "Which database of the set this is.",
        ),
        FieldSpec::text(
            "url",
            "Address",
            "libsql://host:port?tls=0 for a sqld on this computer, https://... for one behind TLS.",
        ),
        FieldSpec::secret(
            "token",
            "AzCtl's token",
            "A token signed by THIS database's key; stored encrypted.",
        ),
    ],
};

/// Every provider type, in the order the type list shows them: by hand first, then the types with
/// an API, then storage, then the databases of the control plane's set.
pub fn types() -> Vec<&'static ProviderType> {
    let mut v: Vec<&'static ProviderType> = vec![&MANUAL];
    v.extend(super::adapters::TYPES.iter().copied());
    v.push(&S3_COMPATIBLE);
    v.push(&TURSO_DATABASE);
    v.push(&SQLD_DATABASE);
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

    /// REVIEW28 C2-5 / RF30 4b: what each pager makes of an answer. A page that names a next page
    /// has one; the last one has none; an answer of another page than the one asked for is an error.
    #[test]
    fn c2_5_a_pager_names_the_next_page_the_last_page_and_a_page_that_is_not_the_one_asked_for() {
        use serde_json::json;
        let meta = |page: u64, next: Value, last: u64| json!({"meta": {"pagination": {"page": page, "next_page": next, "last_page": last}}});
        assert_eq!(Pager::Meta.next(&meta(1, json!(2), 3), 1), Ok(Some(2)));
        assert_eq!(
            Pager::Meta.next(&meta(3, Value::Null, 3), 3),
            Ok(None),
            "the last"
        );
        assert_eq!(
            Pager::Meta.next(
                &json!({"meta": {"pagination": {"page": 1, "last_page": 2}}}),
                1
            ),
            Ok(Some(2)),
            "no next_page: the last page says"
        );
        assert_eq!(
            Pager::Meta.next(&json!({"servers": []}), 1),
            Ok(None),
            "an answer with no pagination is one page"
        );
        let wrong = Pager::Meta.next(&meta(1, json!(2), 3), 2).unwrap_err();
        assert!(
            wrong.contains("page 2") && wrong.contains("page 1"),
            "{wrong}"
        );

        let info = |page: u64, total_pages: u64| json!({"result_info": {"page": page, "per_page": 500, "total_pages": total_pages}});
        assert_eq!(Pager::ResultInfo.next(&info(1, 2), 1), Ok(Some(2)));
        assert_eq!(Pager::ResultInfo.next(&info(2, 2), 2), Ok(None));
        assert_eq!(
            Pager::ResultInfo.next(
                &json!({"result_info": {"page": 1, "per_page": 20, "total_count": 41}}),
                1
            ),
            Ok(Some(2)),
            "no total_pages: the count over the page size says (41 over 20 is 3 pages)"
        );
        assert_eq!(
            Pager::ResultInfo.next(
                &json!({"result_info": {"page": 3, "per_page": 20, "total_count": 41}}),
                3
            ),
            Ok(None)
        );
        assert_eq!(
            Pager::ResultInfo.next(&json!({"result": []}), 1),
            Ok(None),
            "no result_info: one page"
        );
        assert!(Pager::ResultInfo.next(&info(1, 2), 2).is_err());
        assert_eq!(
            Pager::None.next(&meta(1, json!(2), 3), 1),
            Ok(None),
            "one answer"
        );
    }

    /// RF30 4b: a type states how its lists are paged, in its table and nowhere else; a type
    /// with no API has no lists, and the pager is no part of the type list's document.
    #[test]
    fn c2_5_a_type_states_its_pager_in_its_table_and_the_document_does_not_show_it() {
        assert_eq!(MANUAL.pager, Pager::None);
        assert_eq!(S3_COMPATIBLE.pager, Pager::None);
        // the pager is no part of the type list's document
        let v = serde_json::to_value(types_doc()).unwrap();
        assert!(v["types"][0].get("pager").is_none(), "{v}");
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
