//! The mailboxes of the sample server as its answers to JMAP requests: anna@ and ben@example.org are there, each with a
//! password, two app passwords, two signed-in programs and one device that gets notices. A new password ends them.

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

use serde_json::{json, Value};

use crate::ws_fakes::{CASE_CONNECT, SAMPLE_PASSWORD};

/// The mailboxes that got a new password, and whether their app passwords stayed.
#[derive(Clone, Debug, Default)]
pub(crate) struct SampleKeys(Arc<Mutex<BTreeMap<String, bool>>>);

impl SampleKeys {
    /// What the server prints for the requests of `script`. `None`: a request it does not know.
    pub(crate) fn answer(&self, script: &str) -> Option<String> {
        let mut changed = self.0.lock().ok()?;
        let mut out = String::new();
        let mut after = String::new();
        for part in script.split("<<'AZBODY'\n").skip(1) {
            let request: Value = serde_json::from_str(part.split("\nAZBODY\n").next()?).ok()?;
            let mut asked = "";
            let mut answers = Vec::new();
            for call in request.get("methodCalls")?.as_array()? {
                let (method, arguments) = (call.get(0)?.as_str()?, call.get(1)?);
                let account = arguments.get("accountId").and_then(Value::as_str).unwrap_or("");
                let answer = match method {
                    "x:Domain/get" => json!({"list": [{"id": "b", "name": CASE_CONNECT}]}),
                    "x:Account/query" => {
                        asked = ["anna", "ben"].into_iter().find(|name| arguments.pointer("/filter/name").and_then(Value::as_str) == Some(*name)).unwrap_or("");
                        json!({"ids": if asked.is_empty() { Vec::new() } else { vec![asked] }})
                    }
                    "x:Account/get" if asked.is_empty() => json!({"list": []}),
                    "x:Account/get" => {
                        let mut keys = vec!["Password"];
                        if changed.get(asked).copied().unwrap_or(true) {
                            keys.extend(["AppPassword", "AppPassword"]);
                        }
                        let keys: serde_json::Map<String, Value> = keys.iter().enumerate().map(|(n, kind)| (n.to_string(), json!({"@type": kind}))).collect();
                        json!({"list": [{"id": asked, "@type": "User", "name": asked, "domainId": "b", "credentials": keys}]})
                    }
                    "x:OAuthGrant/get" if changed.contains_key(account) => json!({"list": []}),
                    "x:OAuthGrant/get" => json!({"list": [{"id": "phone"}, {"id": "tablet"}]}),
                    "x:MailRule/get" | "SieveScript/get" | "VacationResponse/get" => json!({"list": []}),
                    "x:Account/set" => {
                        let (id, change) = arguments.get("update")?.as_object()?.iter().next()?;
                        let had = if changed.contains_key(id) { json!([]) } else { json!([{"id": "phone"}]) };
                        let stays = change.get("credentials").is_none() && changed.get(id).copied().unwrap_or(true);
                        changed.insert(id.clone(), stays);
                        let push = json!({"methodResponses": [["PushSubscription/get", {"list": had}, "p"], ["PushSubscription/set", {}, "d"], ["PushSubscription/get", {"list": []}, "l"]]});
                        after = format!("AZ-SECRET={SAMPLE_PASSWORD}\nAZ-PUSH={push}\n");
                        json!({"updated": {id: null}})
                    }
                    _ => return None,
                };
                answers.push(json!([method, answer, call.get(2)?]));
            }
            out.push_str(&format!("AZ-HTTP=200\nAZ-JMAP={}\n", json!({"methodResponses": answers})));
        }
        Some(out + &after)
    }
}
